#include "AssetForgeBridgeModule.h"
#include "AssetForgeInternal.h"

#include "AssetExportTask.h"
#include "AssetImportTask.h"
#include "AssetToolsModule.h"
#include "ContentBrowserModule.h"
#include "DesktopPlatformModule.h"
#include "IAssetTools.h"
#include "IDesktopPlatform.h"
#include "Dom/JsonObject.h"
#include "Editor.h"
#include "Engine/StaticMesh.h"
#include "Engine/SkeletalMesh.h"
#include "Engine/Texture2D.h"
#include "Misc/SecureHash.h"
#include "Sound/SoundWave.h"
#include "Exporters/Exporter.h"
#include "HAL/FileManager.h"
#include "HAL/PlatformProcess.h"
#include "Framework/Application/SlateApplication.h"
#include "Framework/MultiBox/MultiBoxExtender.h"
#include "Misc/App.h"
#include "Misc/DateTime.h"
#include "Misc/EngineVersion.h"
#include "Misc/FileHelper.h"
#include "Misc/PackageName.h"
#include "Misc/Paths.h"
#include "GenericPlatform/GenericPlatformMisc.h"
#include "Misc/MessageDialog.h"
#include "Modules/ModuleManager.h"
#include "Serialization/JsonReader.h"
#include "Serialization/JsonSerializer.h"
#include "UObject/Package.h"
#include "UObject/StrongObjectPtr.h"
#include "UObject/UObjectGlobals.h"
#if ENGINE_MAJOR_VERSION >= 5
#include "AssetRegistry/AssetRegistryModule.h"
using FBridgeTicker = FTSTicker;
#else
#include "AssetRegistryModule.h"
using FBridgeTicker = FTicker;
#endif

DEFINE_LOG_CATEGORY_STATIC(LogAssetForgeBridge, Log, All);
IMPLEMENT_MODULE(FAssetForgeBridgeModule, AssetForgeBridge)

namespace AssetForge
{
using FSource = TPair<FString, FString>;

constexpr int64 MaxSourceBytes = 512ll * 1024ll * 1024ll;
constexpr int64 MaxQueuedBytes = 2ll * 1024ll * 1024ll * 1024ll;
constexpr int32 MaxQueuedSources = 64;

FString Field(const FObject& Obj, const TCHAR* Name)
{
    FString Value;
    Obj->TryGetStringField(Name, Value);
    return Value;
}

bool WriteJson(const FString& File, const FObject& Obj, bool bReplace)
{
    FString Json;
    const auto Writer = TJsonWriterFactory<>::Create(&Json);
    if (!FJsonSerializer::Serialize(Obj, Writer)) return false;
    const FString Temp = File + TEXT(".") + FGuid::NewGuid().ToString(EGuidFormats::Digits) + TEXT(".tmp");
    if (FFileHelper::SaveStringToFile(Json, *Temp, FFileHelper::EEncodingOptions::ForceUTF8WithoutBOM)
        && IFileManager::Get().Move(*File, *Temp, bReplace, false, false, true)) return true;
    IFileManager::Get().Delete(*Temp);
    UE_LOG(LogAssetForgeBridge, Error, TEXT("Cannot publish %s"), *File);
    return false;
}

bool ValidHex(const FString& Text, int32 Length)
{
    if (Text.Len() != Length) return false;
    for (TCHAR Ch : Text)
        if (!((Ch >= '0' && Ch <= '9') || (Ch >= 'a' && Ch <= 'f'))) return false;
    return true;
}

bool Identifier(const FString& Name)
{
    if (Name.IsEmpty() || Name.Len() > 96) return false;
    for (TCHAR Ch : Name)
        if (!(Ch == '_' || (Ch >= '0' && Ch <= '9') || (Ch >= 'a' && Ch <= 'z') || (Ch >= 'A' && Ch <= 'Z'))) return false;
    return true;
}

bool GameFolder(const FString& Path)
{
    if (Path == TEXT("/Game")) return true;
    if (!Path.StartsWith(TEXT("/Game/"), ESearchCase::CaseSensitive) || Path.Contains(TEXT("//"))
        || Path.EndsWith(TEXT("/")) || Path.Len() > 160 || Path.Contains(TEXT("."))) return false;
    return FPackageName::IsValidLongPackageName(Path);
}

FString EngineVersion()
{
    const auto& V = FEngineVersion::Current();
    return FString::Printf(TEXT("%d.%d.%d"), V.GetMajor(), V.GetMinor(), V.GetPatch());
}

bool Fail(const FObject& Result, const FString& Reason)
{
    Result->SetStringField(TEXT("error"), Reason);
    return false;
}

IAssetRegistry& Registry()
{
    return FModuleManager::LoadModuleChecked<FAssetRegistryModule>("AssetRegistry").Get();
}

// Hold one metadata-only snapshot on the editor thread. Paging must not
// re-enumerate a changing registry or load the assets between requests.
struct FRegistrySnapshot
{
    FString Id;
    FString Folder;
    TArray<FAssetData> Items;
    int32 Offset = 0;
    double Deadline = 0;
};
static TUniquePtr<FRegistrySnapshot> Snapshot;

bool ListAssets(const FObject& Cmd, const FObject& Result)
{
    const FString Folder = Field(Cmd, TEXT("destinationPath"));
    if (!GameFolder(Folder)) return Fail(Result, TEXT("Invalid /Game folder"));
    const bool bPaged = Cmd->HasField(TEXT("pageSize"));
    int32 PageSize = 2000;
    if (bPaged && (!Cmd->TryGetNumberField(TEXT("pageSize"), PageSize) || PageSize < 1 || PageSize > 2000))
        return Fail(Result, TEXT("Invalid page size"));
    FRegistrySnapshot Local;
    FRegistrySnapshot* Page = &Local;
    if (Cmd->HasField(TEXT("snapshotId")) || Cmd->HasField(TEXT("offset")))
    {
        int32 Offset = 0;
        if (!bPaged || !Snapshot || Snapshot->Deadline < FPlatformTime::Seconds() || Snapshot->Folder != Folder
            || Snapshot->Id != Field(Cmd, TEXT("snapshotId")) || !Cmd->TryGetNumberField(TEXT("offset"), Offset)
            || Offset != Snapshot->Offset)
            return Fail(Result, TEXT("工程快照已变化，请重新刷新对象"));
        Page = Snapshot.Get();
    }
    else
    {
        if (bPaged)
        {
            if (Registry().IsLoadingAssets()) return Fail(Result, TEXT("注册表仍在扫描，请稍后刷新对象"));
            Snapshot = MakeUnique<FRegistrySnapshot>();
            Page = Snapshot.Get();
            Page->Id = Field(Cmd, TEXT("requestId"));
            Page->Folder = Folder;
        }
        Registry().GetAssetsByPath(FName(*Folder), Page->Items, true);
    }
    FValues Entries;
    const int32 End = Page->Offset + FMath::Min(PageSize, Page->Items.Num() - Page->Offset);
    for (; Page->Offset < End; ++Page->Offset)
    {
        const FAssetData& Asset = Page->Items[Page->Offset];
        FObject Item = MakeShared<FJsonObject>();
#if ENGINE_MAJOR_VERSION >= 5 && ENGINE_MINOR_VERSION >= 1
        Item->SetStringField(TEXT("path"), Asset.GetObjectPathString());
        Item->SetStringField(TEXT("kind"), Asset.AssetClassPath.GetAssetName().ToString());
#else
        Item->SetStringField(TEXT("path"), Asset.ObjectPath.ToString());
        Item->SetStringField(TEXT("kind"), Asset.AssetClass.ToString());
#endif
        Entries.Add(MakeShared<FJsonValueObject>(Item));
    }
    Result->SetNumberField(TEXT("total"), Page->Items.Num());
    if (bPaged)
    {
        Result->SetStringField(TEXT("snapshotId"), Page->Id);
        if (Page->Offset < Page->Items.Num())
        {
            Page->Deadline = FPlatformTime::Seconds() + 60.0;
            Result->SetNumberField(TEXT("nextOffset"), Page->Offset);
        }
        else Snapshot.Reset();
    }
    Result->SetBoolField(TEXT("registryLoading"), Registry().IsLoadingAssets());
    Result->SetArrayField(TEXT("objects"), Entries);
    return true;
}

// The desktop supplies paths from a successful import with an identical fingerprint.
// Check the actual packages in this project again before reusing any of them.
bool AlreadySaved(const FObject& Item, const FString& Destination, FValues& Paths)
{
    const FValues* Previous = nullptr;
    if (!Item->TryGetArrayField(TEXT("existing"), Previous) || !Previous || !Previous->Num()) return false;
    for (const auto& Value : *Previous)
    {
        FString Path;
        if (!Value->TryGetString(Path) || !Path.StartsWith(Destination + TEXT("/"))) return false;
        const FString Package = FPackageName::ObjectPathToPackageName(Path);
        if (!FPackageName::IsValidLongPackageName(Package) || !FPackageName::DoesPackageExist(Package)) return false;
#if ENGINE_MAJOR_VERSION >= 5 && ENGINE_MINOR_VERSION >= 1
        const FAssetData Asset = Registry().GetAssetByObjectPath(FSoftObjectPath(Path));
#else
        const FAssetData Asset = Registry().GetAssetByObjectPath(FName(*Path));
#endif
        if (!Asset.IsValid() || Asset.IsRedirector()) return false;
    }
    Paths = *Previous;
    return true;
}

bool SourceAllowed(const FString& Source)
{
    static const TArray<FString> Extensions = { TEXT("fbx"), TEXT("obj"), TEXT("glb"), TEXT("gltf"),
        TEXT("tga"), TEXT("png"), TEXT("jpg"), TEXT("jpeg"), TEXT("exr"), TEXT("hdr"), TEXT("wav") };
    return !FPaths::IsRelative(Source) && Extensions.Contains(FPaths::GetExtension(Source).ToLower())
        && IFileManager::Get().FileSize(*Source) > 0;
}

bool LinkAllowed(const FString& Source)
{
    const FString Extension = FPaths::GetExtension(Source).ToLower();
    return !FPaths::IsRelative(Source)
        && (Extension == TEXT("uasset") || Extension == TEXT("umap"))
        && IFileManager::Get().FileSize(*Source) > 0;
}

bool IdenticalFiles(const FString& First, const FString& Second)
{
    IFileManager& Files = IFileManager::Get();
    TUniquePtr<FArchive> A(Files.CreateFileReader(*First));
    TUniquePtr<FArchive> B(Files.CreateFileReader(*Second));
    if (!A || !B || A->TotalSize() < 0 || A->TotalSize() != B->TotalSize()) return false;
    constexpr int32 Chunk = 128 * 1024;
    TArray<uint8> Buffer;
    Buffer.SetNumUninitialized(Chunk * 2);
    for (int64 Left = A->TotalSize(); Left > 0; Left -= Chunk)
    {
        const int64 Size = FMath::Min<int64>(Chunk, Left);
        A->Serialize(Buffer.GetData(), Size);
        B->Serialize(Buffer.GetData() + Chunk, Size);
        if (A->IsError() || B->IsError() || FMemory::Memcmp(Buffer.GetData(), Buffer.GetData() + Chunk, Size)) return false;
    }
    return true;
}

bool LinkOne(const FObject& Item, const FObject& Row)
{
    const FString Source = Field(Item, TEXT("source"));
    const FString Target = Field(Item, TEXT("destinationPath"));
    if (!LinkAllowed(Source) || !GameFolder(Target))
        return Fail(Row, TEXT("Invalid UE asset source or destination"));
    const FString RelativeContent = Target == TEXT("/Game") ? TEXT("") : Target.Mid(6);
    const FString DestinationDir = FPaths::ConvertRelativePathToFull(
        FPaths::Combine(FPaths::ProjectContentDir(), RelativeContent));
    if (!IFileManager::Get().MakeDirectory(*DestinationDir, true))
        return Fail(Row, TEXT("Could not create project Content folder"));

    const FString SourceStem = FPaths::Combine(FPaths::GetPath(Source), FPaths::GetBaseFilename(Source));
    const FString Package = Target / FPaths::GetBaseFilename(Source);
    if (!FPackageName::IsValidLongPackageName(Package)) return Fail(Row, TEXT("Invalid UE package path"));
    const FString OtherExt = Source.EndsWith(TEXT(".umap")) ? TEXT(".uasset") : TEXT(".umap");
    const FString OtherPackage = DestinationDir / (FPaths::GetBaseFilename(Source) + OtherExt);
    if (IFileManager::Get().FileExists(*OtherPackage))
        return Fail(Row, TEXT("A package of another type already uses this name"));
    TArray<FString> Pending;
    for (const TCHAR* Ext : {TEXT(".uexp"), TEXT(".ubulk"), TEXT(".m.ubulk"), TEXT(".uptnl"),
                             TEXT(".ushaderbytecode"), TEXT(".ushadercode"), TEXT(".bin")})
        if (IFileManager::Get().FileExists(*(SourceStem + Ext))) Pending.Add(SourceStem + Ext);
    Pending.Add(Source);
    // Check the whole package before copying any sidecars. The main package is
    // written last, so the registry never sees an incomplete new asset.
    TArray<FString> Missing;
    for (const FString& Companion : Pending)
    {
        const FString Destination = DestinationDir / FPaths::GetCleanFilename(Companion);
        if (!IFileManager::Get().FileExists(*Destination)) Missing.Add(Companion);
        else if (!IdenticalFiles(Companion, Destination))
            return Fail(Row, TEXT("Destination already contains a different package"));
    }
    for (const FString& Companion : Missing)
    {
        const FString Destination = DestinationDir / FPaths::GetCleanFilename(Companion);
        if (IFileManager::Get().Copy(*Destination, *Companion, false, false, false, nullptr) != COPY_OK)
            return Fail(Row, TEXT("Could not copy UE asset package"));
    }
    TArray<FAssetData> Assets;
    Registry().GetAssetsByPackageName(FName(*Package), Assets);
    if (!Missing.IsEmpty() || Assets.IsEmpty())
    {
        Registry().ScanFilesSynchronous({DestinationDir / FPaths::GetCleanFilename(Source)}, true);
        Assets.Reset();
        Registry().GetAssetsByPackageName(FName(*Package), Assets);
    }
    if (Assets.IsEmpty()) return Fail(Row, TEXT("UE could not recognize the copied package"));
    FValues Paths;
    for (const FAssetData& Asset : Assets)
    {
#if ENGINE_MAJOR_VERSION >= 5 && ENGINE_MINOR_VERSION >= 1
        Paths.Add(MakeShared<FJsonValueString>(Asset.GetObjectPathString()));
#else
        Paths.Add(MakeShared<FJsonValueString>(Asset.ObjectPath.ToString()));
#endif
    }
    Row->SetStringField(TEXT("source"), Source);
    Row->SetStringField(TEXT("destinationPath"), Target);
    Row->SetArrayField(TEXT("objectPaths"), Paths);
    Row->SetStringField(TEXT("status"), TEXT("linked"));
    return true;
}

bool LinkAssets(const FObject& Cmd, const FObject& Result)
{
    const FValues* Items = nullptr;
    if (!Cmd->TryGetArrayField(TEXT("items"), Items) || !Items || !Items->Num() || Items->Num() > MaxQueuedSources)
        return Fail(Result, TEXT("Expected 1 to 64 UE assets"));
    FValues Results;
    bool bAll = true;
    for (const auto& Value : *Items)
    {
        const TSharedPtr<FJsonObject>* Item = nullptr;
        FObject Row = MakeShared<FJsonObject>();
        if (!Value->TryGetObject(Item) || !Item || !Item->IsValid()
            || !LinkOne(Item->ToSharedRef(), Row)) bAll = false;
        Results.Add(MakeShared<FJsonValueObject>(Row));
    }
    Result->SetArrayField(TEXT("results"), Results);
    return bAll ? true : Fail(Result, TEXT("One or more UE assets could not be linked"));
}

bool MakeSourceItem(const FString& Source, const FString& Destination, FObject& OutItem)
{
    if (!SourceAllowed(Source) || IFileManager::Get().FileSize(*Source) > MaxSourceBytes)
        return false;
    TArray<uint8> Bytes;
    if (!FFileHelper::LoadFileToArray(Bytes, *Source) || Bytes.Num() == 0)
        return false;
    FSHA256Signature Signature;
    if (!FPlatformMisc::GetSHA256Signature(Bytes.GetData(), static_cast<uint32>(Bytes.Num()), Signature))
        return false;
    OutItem->SetStringField(TEXT("source"), FPaths::ConvertRelativePathToFull(Source));
    OutItem->SetStringField(TEXT("sha256"), Signature.ToString());
    OutItem->SetStringField(TEXT("destinationPath"), Destination);
    return true;
}

FString SafeFolderSegment(const FString& Segment)
{
    FString Result;
    for (TCHAR Ch : Segment)
        Result.AppendChar((FChar::IsAlnum(Ch) || Ch == '_' || Ch == '-') ? Ch : '_');
    return Result.IsEmpty() ? TEXT("_") : Result.Left(64);
}

FString DestinationForSource(const FString& Base, const FString& SourceRoot, const FString& Source)
{
    if (SourceRoot.IsEmpty()) return Base;
    FString Relative = FPaths::ConvertRelativePathToFull(Source);
    FPaths::MakePathRelativeTo(Relative, *(FPaths::ConvertRelativePathToFull(SourceRoot) + TEXT("/")));
    FString Directory = FPaths::GetPath(Relative).Replace(TEXT("\\"), TEXT("/"));
    if (Directory.IsEmpty() || Directory == TEXT(".")) return Base;
    TArray<FString> Segments;
    Directory.ParseIntoArray(Segments, TEXT("/"), true);
    FString Result = Base;
    for (const FString& Segment : Segments)
        Result /= SafeFolderSegment(Segment);
    return GameFolder(Result) ? Result : Base;
}

bool ImportOne(const FObject& Item, const FString& Destination, const FObject& Row)
{
    const FString Source = Field(Item, TEXT("source"));
    const FString Target = Field(Item, TEXT("destinationPath")).IsEmpty()
        ? Destination : Field(Item, TEXT("destinationPath"));
    Row->SetStringField(TEXT("sha256"), Field(Item, TEXT("sha256")));
    Row->SetStringField(TEXT("name"), FPaths::GetCleanFilename(Source));
    Row->SetStringField(TEXT("status"), TEXT("failed"));
    FValues Paths;
    if (AlreadySaved(Item, Target, Paths))
    {
        Row->SetStringField(TEXT("status"), TEXT("skipped"));
        Row->SetArrayField(TEXT("objectPaths"), Paths);
        return true;
    }
    const FString Package = Target + TEXT("/") + FPaths::GetBaseFilename(Source);
    if (FPackageName::IsValidLongPackageName(Package)
        && (FPackageName::DoesPackageExist(Package) || FindPackage(nullptr, *Package)))
        return Fail(Row, TEXT("Name conflict. Choose another destination folder. Existing assets were preserved."));

    TStrongObjectPtr<UAssetImportTask> Task(NewObject<UAssetImportTask>());
    Task->Filename = Source;
    Task->DestinationPath = Target;
    Task->bAutomated = true;
    Task->bReplaceExisting = false;
    Task->bReplaceExistingSettings = false;
    Task->bSave = true;
#if ENGINE_MAJOR_VERSION >= 5 && ENGINE_MINOR_VERSION >= 1
    Task->bAsync = false;
#endif
    TArray<UAssetImportTask*> Tasks = { Task.Get() };
    FModuleManager::LoadModuleChecked<FAssetToolsModule>("AssetTools").Get().ImportAssetTasks(Tasks);
    TArray<FString> Imported = Task->ImportedObjectPaths;
#if ENGINE_MAJOR_VERSION >= 5 && ENGINE_MINOR_VERSION >= 1
    for (UObject* Object : Task->GetObjects())
        if (IsValid(Object) && Object->IsAsset()) Imported.AddUnique(Object->GetPathName());
#endif
    if (!Imported.Num()) return Fail(Row, TEXT("UE created no assets. Check the importer and Output Log."));
    for (const FString& Path : Imported)
    {
        const FString LongName = FPackageName::ObjectPathToPackageName(Path);
        if (!Path.StartsWith(Target + TEXT("/")) || !FPackageName::IsValidLongPackageName(LongName)
            || !FPackageName::DoesPackageExist(LongName))
            return Fail(Row, TEXT("UE did not save the expected package: ") + LongName);
        Paths.Add(MakeShared<FJsonValueString>(Path));
    }
    Row->SetArrayField(TEXT("objectPaths"), Paths);
    Row->SetStringField(TEXT("status"), TEXT("imported"));
    return true;
}

bool ImportAssets(const FObject& Cmd, const FObject& Result, const FString& Root, bool bContent)
{
    const FValues* Items = nullptr;
    if (!Cmd->TryGetArrayField(TEXT("items"), Items) || !Items || !Items->Num() || Items->Num() > 32)
        return Fail(Result, TEXT("Expected 1 to 32 sources"));
    for (const auto& Value : *Items)
    {
        const TSharedPtr<FJsonObject>* Item = nullptr;
        if (!Value->TryGetObject(Item) || !Item || !Item->IsValid()
            || !SourceAllowed(Field(Item->ToSharedRef(), TEXT("source")))
            || !ValidHex(Field(Item->ToSharedRef(), TEXT("sha256")), 64))
            return Fail(Result, TEXT("Invalid source file or hash"));
        const FString ItemDestination = Field(Item->ToSharedRef(), TEXT("destinationPath"));
        if (!ItemDestination.IsEmpty() && !GameFolder(ItemDestination))
            return Fail(Result, TEXT("Invalid per-file destination"));
    }

    FString Destination = Field(Cmd, TEXT("destinationPath"));
    FString PluginDir;
    FString Name;
    if (bContent)
    {
        Name = Field(Cmd, TEXT("pluginName"));
        if (!Identifier(Name) || !Name.StartsWith(TEXT("AF_"), ESearchCase::CaseSensitive)
            || Name.Len() < 4 || Name.Len() > 48)
            return Fail(Result, TEXT("Expected a plugin name such as AF_Props"));
        const FString Mount = TEXT("/") + Name + TEXT("/");
        PluginDir = Root / TEXT("content") / (TEXT("UE") + EngineVersion()) / Name;
        const FString Directory = PluginDir / TEXT("Content");
        if (FPackageName::MountPointExists(Mount) || IFileManager::Get().DirectoryExists(*PluginDir))
            return Fail(Result, TEXT("Plugin already exists. Choose a new name."));
        if (!IFileManager::Get().MakeDirectory(*Directory, true))
            return Fail(Result, TEXT("Could not create content directory"));
        FPackageName::RegisterMountPoint(Mount, Directory + TEXT("/"));
        Destination = Mount + TEXT("Shared");
    }
    else if (!GameFolder(Destination)) return Fail(Result, TEXT("Expected a /Game destination"));

    FValues Results;
    bool bAll = true;
    for (const auto& Value : *Items)
    {
        FObject Row = MakeShared<FJsonObject>();
        if (!ImportOne(Value->AsObject().ToSharedRef(), Destination, Row)) bAll = false;
        Results.Add(MakeShared<FJsonValueObject>(Row));
    }
    Result->SetArrayField(TEXT("results"), Results);
    if (!bAll) return Fail(Result, TEXT("One or more imports failed. Check individual results."));
    if (bContent)
    {
        FObject Manifest = MakeShared<FJsonObject>();
        Manifest->SetStringField(TEXT("engineVersion"), EngineVersion());
        Manifest->SetArrayField(TEXT("assets"), Results);
        FObject Plugin = MakeShared<FJsonObject>();
        Plugin->SetNumberField(TEXT("FileVersion"), 3);
        Plugin->SetNumberField(TEXT("Version"), 1);
        Plugin->SetStringField(TEXT("VersionName"), TEXT("1.0"));
        Plugin->SetStringField(TEXT("FriendlyName"), Name);
        Plugin->SetStringField(TEXT("Category"), TEXT("AssetForge"));
        // UE compares the descriptor with the engine's compatible build, e.g. 5.7.0 on 5.7.4.
        Plugin->SetStringField(TEXT("EngineVersion"), FEngineVersion::CompatibleWith().ToString(EVersionComponent::Patch));
        Plugin->SetBoolField(TEXT("CanContainContent"), true);
        if (!WriteJson(PluginDir / TEXT("AssetForgeManifest.json"), Manifest)
            || !WriteJson(PluginDir / (Name + TEXT(".uplugin")), Plugin))
            return Fail(Result, TEXT("Failed to publish the content plugin"));
        Result->SetStringField(TEXT("output"), PluginDir);
    }
    return true;
}

bool ExportObjectFile(UObject* Asset, const FString& Folder, FString& Output, FString& Error)
{
    if (!Asset || !Asset->IsAsset() || !Asset->GetPathName().StartsWith(TEXT("/Game/")))
    {
        Error = TEXT("Cannot load the specified project asset");
        return false;
    }
    FString Extension;
    if (Asset->IsA<UStaticMesh>() || Asset->IsA<USkeletalMesh>()) Extension = TEXT("fbx");
    else if (Asset->IsA<UTexture2D>()) Extension = TEXT("tga");
    else if (Asset->IsA<USoundWave>()) Extension = TEXT("wav");
    else
    {
        Error = TEXT("This UE class has no direct source exporter");
        return false;
    }
    if (!IFileManager::Get().MakeDirectory(*Folder, true))
    {
        Error = TEXT("Export directory unavailable");
        return false;
    }
    Output = Folder / (Asset->GetName() + TEXT(".") + Extension);
    if (IFileManager::Get().FileExists(*Output))
    {
        Error = TEXT("Output already exists");
        return false;
    }
    TStrongObjectPtr<UAssetExportTask> Task(NewObject<UAssetExportTask>());
    Task->Object = Asset;
    Task->Filename = Output;
    Task->bAutomated = true;
    Task->bPrompt = false;
    // This request owns a fresh output folder. The guard above rejects
    // collisions. Skip UE's optional read-back of a nonexistent previous file.
    Task->bReplaceIdentical = true;
    Task->bWriteEmptyFiles = false;
    if (!UExporter::RunAssetExportTask(Task.Get()) || IFileManager::Get().FileSize(*Output) <= 0)
    {
        IFileManager::Get().Delete(*Output);
        Error = TEXT("Export failed. ") + FString::Join(Task->Errors, TEXT(" "));
        return false;
    }
    return true;
}

bool ExportAsset(const FObject& Cmd, const FObject& Result, const FString& Folder)
{
    FString Path = Field(Cmd, TEXT("assetPath"));
    const FString Package = FPackageName::ObjectPathToPackageName(Path);
    if (!GameFolder(Package) || Package == TEXT("/Game") || !FPackageName::DoesPackageExist(Package))
        return Fail(Result, TEXT("Asset not found in /Game"));
    if (Path == Package) Path += TEXT(".") + FPackageName::GetShortName(Package);
    if (!FPackageName::IsValidObjectPath(Path)) return Fail(Result, TEXT("Invalid object path"));
    UObject* Asset = LoadObject<UObject>(nullptr, *Path);
    if (!Asset || !Asset->IsAsset() || !Asset->GetPathName().StartsWith(TEXT("/Game/")))
        return Fail(Result, TEXT("Cannot load the specified project asset"));
    FString File, Error;
    if (!ExportObjectFile(Asset, Folder, File, Error)) return Fail(Result, Error);
    Result->SetStringField(TEXT("output"), File);
    return true;
}

} // namespace AssetForge

using namespace AssetForge;

void FAssetForgeBridgeModule::StartupModule()
{
    if (IsRunningCommandlet() || IsRunningGame() || !FPaths::IsProjectFilePathSet()) return;
    Root = FPaths::ConvertRelativePathToFull(FPaths::ProjectSavedDir() / TEXT("AssetForgeBridge"));
    Session = FGuid::NewGuid().ToString(EGuidFormats::Digits).ToLower();
    if (!IFileManager::Get().MakeDirectory(*(Root / TEXT("inbox")), true)
        || !IFileManager::Get().MakeDirectory(*(Root / TEXT("outbox")), true)) return;
    RegisterContentBrowserMenus();
    TickHandle = FBridgeTicker::GetCoreTicker().AddTicker(
        FTickerDelegate::CreateRaw(this, &FAssetForgeBridgeModule::Tick), 0.08f);
    UE_LOG(LogAssetForgeBridge, Display, TEXT("AssetForge Bridge online at %s"), *Root);
}

void FAssetForgeBridgeModule::ShutdownModule()
{
    ActiveExtraction = nullptr;
    Snapshot.Reset();
    RemoveContentBrowserMenus();
    if (TickHandle.IsValid())
    {
        FBridgeTicker::GetCoreTicker().RemoveTicker(TickHandle);
        TickHandle.Reset();
        WriteStatus(false);
    }
}

void FAssetForgeBridgeModule::RegisterContentBrowserMenus()
{
    FContentBrowserModule& ContentBrowser = FModuleManager::LoadModuleChecked<FContentBrowserModule>(TEXT("ContentBrowser"));
    AssetMenuDelegate = FContentBrowserMenuExtender_SelectedAssets::CreateRaw(
        this, &FAssetForgeBridgeModule::ExtendAssetContextMenu);
    PathMenuDelegate = FContentBrowserMenuExtender_SelectedPaths::CreateRaw(
        this, &FAssetForgeBridgeModule::ExtendPathContextMenu);
    TArray<FContentBrowserMenuExtender_SelectedAssets>& AssetMenus = ContentBrowser.GetAllAssetViewContextMenuExtenders();
    TArray<FContentBrowserMenuExtender_SelectedPaths>& PathMenus = ContentBrowser.GetAllPathViewContextMenuExtenders();
    AssetMenus.Add(AssetMenuDelegate);
    PathMenus.Add(PathMenuDelegate);
    AssetMenuDelegateHandle = AssetMenus.Last().GetHandle();
    PathMenuDelegateHandle = PathMenus.Last().GetHandle();
}

void FAssetForgeBridgeModule::RemoveContentBrowserMenus()
{
    if (!FModuleManager::Get().IsModuleLoaded(TEXT("ContentBrowser"))) return;
    FContentBrowserModule& ContentBrowser = FModuleManager::LoadModuleChecked<FContentBrowserModule>(TEXT("ContentBrowser"));
    auto& AssetMenus = ContentBrowser.GetAllAssetViewContextMenuExtenders();
    auto& PathMenus = ContentBrowser.GetAllPathViewContextMenuExtenders();
    AssetMenus.RemoveAll([this](const FContentBrowserMenuExtender_SelectedAssets& Delegate)
    {
        return Delegate.GetHandle() == AssetMenuDelegateHandle;
    });
    PathMenus.RemoveAll([this](const FContentBrowserMenuExtender_SelectedPaths& Delegate)
    {
        return Delegate.GetHandle() == PathMenuDelegateHandle;
    });
}

TSharedRef<FExtender> FAssetForgeBridgeModule::ExtendAssetContextMenu(const TArray<FAssetData>& SelectedAssets)
{
    TSharedRef<FExtender> Extender = MakeShared<FExtender>();
    if (SelectedAssets.IsEmpty()) return Extender;
    TArray<FString> Objects;
    for (const FAssetData& Data : SelectedAssets)
    {
        if (!GameFolder(Data.PackagePath.ToString()) || Data.IsRedirector()) return Extender;
#if ENGINE_MAJOR_VERSION >= 5 && ENGINE_MINOR_VERSION >= 1
        Objects.Add(Data.GetObjectPathString());
#else
        Objects.Add(Data.ObjectPath.ToString());
#endif
    }
    Extender->AddMenuExtension(TEXT("GetAssetActions"), EExtensionHook::After, nullptr,
        FMenuExtensionDelegate::CreateRaw(this, &FAssetForgeBridgeModule::AddImportEntries,
            SelectedAssets[0].PackagePath.ToString(), Objects, false));
    return Extender;
}

TSharedRef<FExtender> FAssetForgeBridgeModule::ExtendPathContextMenu(const TArray<FString>& SelectedPaths)
{
    TSharedRef<FExtender> Extender = MakeShared<FExtender>();
    if (SelectedPaths.IsEmpty()) return Extender;
    for (const FString& Path : SelectedPaths)
        if (!GameFolder(Path)) return Extender;
    Extender->AddMenuExtension(TEXT("PathViewFolderOptions"), EExtensionHook::After, nullptr,
        FMenuExtensionDelegate::CreateRaw(this, &FAssetForgeBridgeModule::AddImportEntries,
            SelectedPaths[0], SelectedPaths, true));
    return Extender;
}

void FAssetForgeBridgeModule::AddImportEntries(FMenuBuilder& MenuBuilder, FString Destination, TArray<FString> Paths, bool bFolders)
{
    MenuBuilder.BeginSection(TEXT("AssetForge"), FText::FromString(TEXT("AssetForge")));
    MenuBuilder.AddMenuEntry(
        FText::FromString(TEXT("提取到 AssetForge 资产库")),
        FText::FromString(bFolders ? TEXT("递归提取所选文件夹。模型、纹理和声音转为源文件，其他类型保留 UE 原包。")
            : TEXT("只提取选中的资产及模型引用的贴图。材质、蓝图等保留 UE 原包。")),
        FSlateIcon(), FUIAction(FExecuteAction::CreateRaw(this, &FAssetForgeBridgeModule::RequestExtraction, Paths, bFolders, false)));
    if (bFolders || Paths.Num() > 1)
        MenuBuilder.AddMenuEntry(
            FText::FromString(TEXT("仅提取静态网格体和贴图")),
            FText::FromString(TEXT("仅导出选区内的静态网格体为 FBX，带上模型引用的项目贴图。选择文件夹时包含子目录。")),
            FSlateIcon(), FUIAction(FExecuteAction::CreateRaw(this, &FAssetForgeBridgeModule::RequestExtraction, Paths, bFolders, true)));
    MenuBuilder.AddMenuEntry(
        FText::FromString(TEXT("导入文件到此文件夹...")),
        FText::FromString(TEXT("选择 FBX、GLB、OBJ、WAV 或贴图，并导入到当前 Content Browser 文件夹")),
        FSlateIcon(),
        FUIAction(FExecuteAction::CreateRaw(this, &FAssetForgeBridgeModule::ImportFromDialog, Destination, false, false)));
    MenuBuilder.AddMenuEntry(
        FText::FromString(TEXT("导入文件夹到此文件夹...")),
        FText::FromString(TEXT("递归选择源资产文件夹，保留相对目录并分批导入")),
        FSlateIcon(),
        FUIAction(FExecuteAction::CreateRaw(this, &FAssetForgeBridgeModule::ImportFromDialog, Destination, true, false)));
    MenuBuilder.AddMenuEntry(
        FText::FromString(TEXT("链接导入 UE 资产文件...")),
        FText::FromString(TEXT("选择 .uasset 或 .umap，复制包文件并刷新目标 Content 文件夹")),
        FSlateIcon(),
        FUIAction(FExecuteAction::CreateRaw(this, &FAssetForgeBridgeModule::ImportFromDialog, Destination, false, true)));
    MenuBuilder.AddMenuEntry(
        FText::FromString(TEXT("链接导入 UE 资产文件夹...")),
        FText::FromString(TEXT("从工程 Content 目录选择时保留原 /Game 路径，避免材质引用丢失。其他来源保留相对目录。")),
        FSlateIcon(),
        FUIAction(FExecuteAction::CreateRaw(this, &FAssetForgeBridgeModule::ImportFromDialog, Destination, true, true)));
    MenuBuilder.AddMenuEntry(
        FText::FromString(TEXT("打开 AssetForge AI 菜单")),
        FText::FromString(TEXT("打开 AssetForge 并直接显示 AI 命令面板")),
        FSlateIcon(),
        FUIAction(FExecuteAction::CreateRaw(this, &FAssetForgeBridgeModule::OpenAssetForge)));
    MenuBuilder.EndSection();
}

void FAssetForgeBridgeModule::ImportFromDialog(FString Destination, bool bFolder, bool bLink)
{
    const void* Parent = FSlateApplication::Get().FindBestParentWindowHandleForDialogs(nullptr);
    IDesktopPlatform* Desktop = FDesktopPlatformModule::Get();
    if (!Desktop) return;
    const FString Filter = bLink
        ? TEXT("Unreal assets (*.uasset;*.umap)|*.uasset;*.umap")
        : TEXT("Source assets (*.fbx;*.obj;*.glb;*.gltf;*.png;*.tga;*.jpg;*.jpeg;*.exr;*.hdr;*.wav)|*.fbx;*.obj;*.glb;*.gltf;*.png;*.tga;*.jpg;*.jpeg;*.exr;*.hdr;*.wav");
    TArray<FString> Files;
    FString SourceRoot;
    bool bSelected = false;
    if (bFolder)
    {
        bSelected = Desktop->OpenDirectoryDialog(Parent, TEXT("选择要导入的源资产文件夹"), FPaths::ProjectDir(), SourceRoot);
        if (bSelected)
            IFileManager::Get().FindFilesRecursive(Files, *SourceRoot, TEXT("*.*"), true, false);
    }
    else
    {
        bSelected = Desktop->OpenFileDialog(Parent, TEXT("选择要导入的源资产文件"), FPaths::ProjectDir(), TEXT(""), Filter, EFileDialogFlags::Multiple, Files);
    }
    if (!bSelected) return;
    Files.RemoveAll([bLink](const FString& File) { return bLink ? !LinkAllowed(File) : !SourceAllowed(File); });
    Files.Sort();
    if (Files.Num() == 0)
    {
        FMessageDialog::Open(EAppMsgType::Ok, FText::FromString(TEXT("没有找到支持的源资产文件。")));
        return;
    }
    if (Files.Num() > MaxQueuedSources)
    {
        FMessageDialog::Open(EAppMsgType::Ok, FText::FromString(TEXT("一次最多导入 64 个文件。请分批选择，避免编辑器卡顿。")));
        return;
    }
    int64 TotalBytes = 0;
    TArray<FSource> Sources;
    for (const FString& File : Files)
    {
        const int64 Size = IFileManager::Get().FileSize(*File);
        if (Size <= 0 || Size > MaxSourceBytes || (TotalBytes += Size) > MaxQueuedBytes)
        {
            FMessageDialog::Open(EAppMsgType::Ok, FText::FromString(TEXT("文件总大小超过 2 GiB，已取消本次导入。请分批导入。")));
            return;
        }
        FString Target = DestinationForSource(Destination, SourceRoot, File);
        if (bLink)
        {
            // UE package references are absolute mount paths. Remapping only the
            // filesystem folders makes a copied mesh silently lose its materials.
            FString Normal = FPaths::ConvertRelativePathToFull(File);
            FPaths::NormalizeFilename(Normal);
            const int32 Mark = Normal.Find(TEXT("/Content/"), ESearchCase::IgnoreCase, ESearchDir::FromEnd);
            if (Mark > 0)
            {
                const FString PackageRoot = Normal.Left(Mark);
                TArray<FString> Projects;
                IFileManager::Get().FindFiles(Projects, *(PackageRoot / TEXT("*.uproject")), true, false);
                if (!Projects.IsEmpty() || PackageRoot.EndsWith(TEXT("/Unreal")))
                {
                    const FString Dir = FPaths::GetPath(Normal.Mid(Mark + 9));
                    const FString Original = Dir.IsEmpty() ? FString(TEXT("/Game")) : FString(TEXT("/Game")) / Dir;
                    if (GameFolder(Original)) Target = Original;
                }
            }
        }
        Sources.Add(FSource(File, Target));
    }
    if (bLink && Sources.ContainsByPredicate([&](const FSource& Source)
        { return Source.Value != DestinationForSource(Destination, SourceRoot, Source.Key); })
        && FMessageDialog::Open(EAppMsgType::YesNo, FText::FromString(
            TEXT("检测到 UE 工程原包。为保留材质和贴图引用，将按原工程的 /Game 路径复制，保留已有文件。继续吗？"))) != EAppReturnType::Yes)
        return;
    if (bLink) QueueLinkImports(Sources);
    else QueueSourceImports(Sources);
}

bool FAssetForgeBridgeModule::QueueSourceImportBatch(const TArray<FSource>& Sources)
{
    FValues Items;
    for (const FSource& Source : Sources)
    {
        FObject Item = MakeShared<FJsonObject>();
        if (!MakeSourceItem(Source.Key, Source.Value, Item)) return false;
        Items.Add(MakeShared<FJsonValueObject>(Item));
    }
    const FString Id = FGuid::NewGuid().ToString(EGuidFormats::Digits).ToLower();
    FObject Command = MakeShared<FJsonObject>();
    Command->SetStringField(TEXT("schemaVersion"), TEXT("2"));
    Command->SetStringField(TEXT("requestId"), Id);
    Command->SetStringField(TEXT("sessionId"), Session);
    Command->SetNumberField(TEXT("expiresAt"), static_cast<double>(FDateTime::UtcNow().ToUnixTimestamp() + 300));
    Command->SetStringField(TEXT("operation"), TEXT("import"));
    Command->SetStringField(TEXT("destinationPath"), Sources[0].Value);
    Command->SetArrayField(TEXT("items"), Items);
    return WriteJson(Root / TEXT("inbox") / (Id + TEXT(".json")), Command);
}

void FAssetForgeBridgeModule::QueueSourceImports(const TArray<FSource>& Sources)
{
    int32 Queued = 0;
    for (int32 Offset = 0; Offset < Sources.Num(); Offset += 32)
    {
        const int32 Count = FMath::Min(32, Sources.Num() - Offset);
        TArray<FSource> Batch;
        Batch.Append(Sources.GetData() + Offset, Count);
        if (!QueueSourceImportBatch(Batch))
        {
            FMessageDialog::Open(EAppMsgType::Ok, FText::FromString(TEXT("AssetForge 无法读取某个源文件，导入已停止。")));
            return;
        }
        Queued += Count;
    }
    OpenAssetForge();
    FMessageDialog::Open(EAppMsgType::Ok, FText::Format(
        FText::FromString(TEXT("已发送 {0} 个源文件到 UE 导入队列。AssetForge 已打开，可在任务与记录中查看。")),
        FText::AsNumber(Queued)));
}

bool FAssetForgeBridgeModule::QueueLinkImportBatch(const TArray<FSource>& Sources)
{
    FValues Items;
    for (const FSource& Source : Sources)
    {
        FObject Item = MakeShared<FJsonObject>();
        Item->SetStringField(TEXT("source"), FPaths::ConvertRelativePathToFull(Source.Key));
        Item->SetStringField(TEXT("destinationPath"), Source.Value);
        Items.Add(MakeShared<FJsonValueObject>(Item));
    }
    const FString Id = FGuid::NewGuid().ToString(EGuidFormats::Digits).ToLower();
    FObject Command = MakeShared<FJsonObject>();
    Command->SetStringField(TEXT("schemaVersion"), TEXT("2"));
    Command->SetStringField(TEXT("requestId"), Id);
    Command->SetStringField(TEXT("sessionId"), Session);
    Command->SetNumberField(TEXT("expiresAt"), static_cast<double>(FDateTime::UtcNow().ToUnixTimestamp() + 300));
    Command->SetStringField(TEXT("operation"), TEXT("link"));
    Command->SetArrayField(TEXT("items"), Items);
    return WriteJson(Root / TEXT("inbox") / (Id + TEXT(".json")), Command);
}

void FAssetForgeBridgeModule::QueueLinkImports(const TArray<FSource>& Sources)
{
    int32 Queued = 0;
    for (int32 Offset = 0; Offset < Sources.Num(); Offset += 32)
    {
        const int32 Count = FMath::Min(32, Sources.Num() - Offset);
        TArray<FSource> Batch;
        Batch.Append(Sources.GetData() + Offset, Count);
        if (!QueueLinkImportBatch(Batch))
        {
            FMessageDialog::Open(EAppMsgType::Ok, FText::FromString(TEXT("AssetForge 无法创建 UE 资产链接请求。")));
            return;
        }
        Queued += Count;
    }
    OpenAssetForge();
    FMessageDialog::Open(EAppMsgType::Ok, FText::Format(
        FText::FromString(TEXT("已发送 {0} 个 UE 资产链接请求。AssetForge 已打开，可继续使用 AI 命令。")),
        FText::AsNumber(Queued)));
}

void FAssetForgeBridgeModule::RequestExtraction(TArray<FString> Paths, bool bFolders, bool bMeshes)
{
    if (Paths.IsEmpty() || Paths.Num() > 4096 || GEditor->PlayWorld)
    {
        FMessageDialog::Open(EAppMsgType::Ok, FText::FromString(TEXT("请结束播放，选择资产或文件夹。超过 4096 项请直接选择父目录。")));
        return;
    }
    // The editor supplies a one-time selection, never a filesystem destination.
    // The desktop resolves both the connected project and its registered library.
    const FString Id = FGuid::NewGuid().ToString(EGuidFormats::Digits).ToLower();
    FObject Request = MakeShared<FJsonObject>();
    Request->SetStringField(TEXT("requestId"), Id);
    Request->SetStringField(TEXT("sessionId"), Session);
    Request->SetStringField(TEXT("mode"), bMeshes ? TEXT("static_mesh") : TEXT("all"));
    Request->SetNumberField(TEXT("expiresAt"), static_cast<double>(FDateTime::UtcNow().ToUnixTimestamp() + 240));
    FValues Selection;
    for (const FString& Path : Paths) Selection.Add(MakeShared<FJsonValueString>(Path));
    Request->SetArrayField(bFolders ? TEXT("sourcePaths") : TEXT("assetPaths"), Selection);
    const FString Requests = Root / TEXT("selections");
    WriteStatus(true);
    if (!IFileManager::Get().MakeDirectory(*Requests, true)
        || !WriteJson(Requests / (Id + TEXT(".json")), Request))
    {
        FMessageDialog::Open(EAppMsgType::Ok, FText::FromString(TEXT("无法保存选区，请检查工程 Saved 目录的写入权限。")));
        return;
    }
    LaunchDesktop(TEXT("--ue-extract ") + Id);
}

void FAssetForgeBridgeModule::OpenAssetForge() const
{
    LaunchDesktop(TEXT("--open-command"));
}

void FAssetForgeBridgeModule::LaunchDesktop(const FString& Arguments) const
{
    TArray<FString> Candidates;
    const FString ProgramFiles = FPlatformMisc::GetEnvironmentVariable(TEXT("ProgramW6432"));
    if (!ProgramFiles.IsEmpty()) Candidates.Add(FPaths::Combine(ProgramFiles, TEXT("AssetForge/assetforge.exe")));
    Candidates.Add(TEXT("D:/Program Files/AssetForge/assetforge.exe"));
    Candidates.Add(FPaths::Combine(FPlatformProcess::BaseDir(), TEXT("assetforge.exe")));
    for (const FString& Candidate : Candidates)
    {
        if (FPaths::FileExists(Candidate))
        {
            FProcHandle Handle = FPlatformProcess::CreateProc(*Candidate, *Arguments, true, false, false, nullptr, 0, nullptr, nullptr);
            if (Handle.IsValid())
            {
                FPlatformProcess::CloseProc(Handle);
                return;
            }
        }
    }
    FMessageDialog::Open(EAppMsgType::Ok, FText::FromString(TEXT("找不到 AssetForge.exe，请先安装桌面程序。")));
}

void FAssetForgeBridgeModule::WriteStatus(bool bOnline) const
{
    FObject Status = MakeShared<FJsonObject>();
    Status->SetStringField(TEXT("schemaVersion"), TEXT("2"));
    Status->SetStringField(TEXT("bridgeVersion"), TEXT("0.2.0"));
    Status->SetBoolField(TEXT("batchExtraction"), true);
    Status->SetStringField(TEXT("engineVersion"), EngineVersion());
    Status->SetStringField(TEXT("projectFile"), FPaths::ConvertRelativePathToFull(FPaths::GetProjectFilePath()));
    Status->SetStringField(TEXT("sessionId"), Session);
    Status->SetBoolField(TEXT("online"), bOnline);
    Status->SetBoolField(TEXT("registryLoading"), bOnline && Registry().IsLoadingAssets());
    Status->SetNumberField(TEXT("unixTime"), static_cast<double>(FDateTime::UtcNow().ToUnixTimestamp()));
    WriteJson(Root / TEXT("status.json"), Status, true);
}

bool FAssetForgeBridgeModule::Tick(float)
{
    if (bBusy || !GEditor || GEditor->PlayWorld || IsGarbageCollecting()) return true;
    TGuardValue<bool> Guard(bBusy, true);
    if (Snapshot && FPlatformTime::Seconds() > Snapshot->Deadline) Snapshot.Reset();
    if (FPlatformTime::Seconds() >= NextHeartbeat)
    {
        WriteStatus(true);
        NextHeartbeat = FPlatformTime::Seconds() + 4.0;
    }
    if (ActiveExtraction)
    {
        if (ActiveExtraction()) ActiveExtraction = nullptr;
        return true;
    }
    if (FPlatformTime::Seconds() < NextPoll) return true;
    NextPoll = FPlatformTime::Seconds() + 0.4;
    TArray<FString> Names;
    IFileManager::Get().FindFiles(Names, *(Root / TEXT("inbox") / TEXT("*.json")), true, false);
    Names.Sort();
    for (const FString& Name : Names)
    {
        if (!ValidHex(FPaths::GetBaseFilename(Name), 32)) continue;
        ProcessCommand(Name);
        // Import and startup discovery can block this ticker for longer than the heartbeat TTL.
        if (FPlatformTime::Seconds() >= NextHeartbeat)
        {
            WriteStatus(true);
            NextHeartbeat = FPlatformTime::Seconds() + 4.0;
        }
        break;
    }
    return true;
}

void FAssetForgeBridgeModule::ProcessCommand(const FString& Name)
{
    const FString Id = FPaths::GetBaseFilename(Name);
    const FString File = Root / TEXT("inbox") / Name;
    const FString Claimed = File + TEXT(".processing");
    const FString Output = Root / TEXT("outbox") / Name;
    // Claim before any side effects. Interrupted requests are never replayed on restart.
    if (!IFileManager::Get().Move(*Claimed, *File, false, false, false, true)) return;
    if (IFileManager::Get().FileExists(*Output))
    {
        IFileManager::Get().Delete(*Claimed);
        return;
    }
    FObject Result = MakeShared<FJsonObject>();
    Result->SetStringField(TEXT("requestId"), Id);
    Result->SetStringField(TEXT("sessionId"), Session);
    Result->SetStringField(TEXT("schemaVersion"), TEXT("2"));
    Result->SetStringField(TEXT("engineVersion"), EngineVersion());
    FString Text;
    TSharedPtr<FJsonObject> Parsed;
    FString Op;
    bool bOk = false;
    if (IFileManager::Get().FileSize(*Claimed) <= 1024 * 1024
        && FFileHelper::LoadFileToString(Text, *Claimed)
        && FJsonSerializer::Deserialize(TJsonReaderFactory<>::Create(Text), Parsed) && Parsed.IsValid())
    {
        const FObject Cmd = Parsed.ToSharedRef();
        Op = Field(Cmd, TEXT("operation"));
        double Deadline = 0;
        const double Now = static_cast<double>(FDateTime::UtcNow().ToUnixTimestamp());
        if (Field(Cmd, TEXT("requestId")) != Id || Field(Cmd, TEXT("schemaVersion")) != TEXT("2")
            || Field(Cmd, TEXT("sessionId")) != Session || !Cmd->TryGetNumberField(TEXT("expiresAt"), Deadline)
            || Deadline < Now || Deadline > Now + 300)
            Fail(Result, TEXT("Invalid, expired or previous-session request"));
        else if (Op == TEXT("ping")) bOk = true;
        else if (Op == TEXT("list")) bOk = ListAssets(Cmd, Result);
        else if (Op == TEXT("import") || Op == TEXT("content"))
            bOk = ImportAssets(Cmd, Result, Root, Op == TEXT("content"));
        else if (Op == TEXT("link"))
            bOk = LinkAssets(Cmd, Result);
        else if (Op == TEXT("export"))
            bOk = ExportAsset(Cmd, Result, Root / TEXT("exports") / Id);
        else if (Op == TEXT("export_batch"))
        {
            TFunction<bool()> Step = BeginExtraction(Cmd, Result, Root / TEXT("outbox"));
            if (Step)
            {
                ActiveExtraction = [this, Step = MoveTemp(Step), Result, Id, Op]() mutable
                {
                    if (!Step()) return false;
                    PublishResult(Id, Result, Op, !Result->HasField(TEXT("error")));
                    return true;
                };
                return;
            }
        }
        else Fail(Result, TEXT("Unsupported operation"));
    }
    else Fail(Result, TEXT("Invalid command file"));
    PublishResult(Id, Result, Op, bOk);
}

void FAssetForgeBridgeModule::PublishResult(const FString& Id, const FObject& Result, const FString& Op, bool bOk)
{
    const FString Output = Root / TEXT("outbox") / (Id + TEXT(".json"));
    const FString Claimed = Root / TEXT("inbox") / (Id + TEXT(".json.processing"));
    Result->SetStringField(TEXT("operation"), Op);
    Result->SetBoolField(TEXT("ok"), bOk);
    Result->SetStringField(TEXT("completedAt"), FDateTime::UtcNow().ToIso8601());
    if (WriteJson(Output, Result)) IFileManager::Get().Delete(*Claimed);
    UE_LOG(LogAssetForgeBridge, Display, TEXT("AssetForge %s completed %s: %s"), *Op, *Id, bOk ? TEXT("ok") : TEXT("failed"));
}
