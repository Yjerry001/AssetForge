#include "AssetForgeBridgeModule.h"

#include "AssetExportTask.h"
#include "AssetImportTask.h"
#include "AssetToolsModule.h"
#include "IAssetTools.h"
#include "Dom/JsonObject.h"
#include "Editor.h"
#include "Engine/StaticMesh.h"
#include "Engine/SkeletalMesh.h"
#include "Engine/Texture2D.h"
#include "Exporters/Exporter.h"
#include "HAL/FileManager.h"
#include "Misc/App.h"
#include "Misc/DateTime.h"
#include "Misc/EngineVersion.h"
#include "Misc/FileHelper.h"
#include "Misc/PackageName.h"
#include "Misc/Paths.h"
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

namespace
{
using FObject = TSharedRef<FJsonObject>;
using FValues = TArray<TSharedPtr<FJsonValue>>;

FString Field(const FObject& Obj, const TCHAR* Name)
{
    FString Value;
    Obj->TryGetStringField(Name, Value);
    return Value;
}

bool WriteJson(const FString& File, const FObject& Obj, bool bReplace = false)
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

bool ListAssets(const FObject& Cmd, const FObject& Result)
{
    const FString Folder = Field(Cmd, TEXT("destinationPath"));
    if (!GameFolder(Folder)) return Fail(Result, TEXT("Invalid /Game folder"));
    TArray<FAssetData> Found;
    Registry().GetAssetsByPath(FName(*Folder), Found, true);
    FValues Entries;
    for (const FAssetData& Asset : Found)
    {
        if (Entries.Num() >= 2000) break;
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
    Result->SetNumberField(TEXT("total"), Found.Num());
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
        TEXT("tga"), TEXT("png"), TEXT("jpg"), TEXT("jpeg"), TEXT("exr"), TEXT("hdr") };
    return !FPaths::IsRelative(Source) && Extensions.Contains(FPaths::GetExtension(Source).ToLower())
        && IFileManager::Get().FileSize(*Source) > 0;
}

bool ImportOne(const FObject& Item, const FString& Destination, const FObject& Row)
{
    const FString Source = Field(Item, TEXT("source"));
    Row->SetStringField(TEXT("sha256"), Field(Item, TEXT("sha256")));
    Row->SetStringField(TEXT("name"), FPaths::GetCleanFilename(Source));
    Row->SetStringField(TEXT("status"), TEXT("failed"));
    FValues Paths;
    if (AlreadySaved(Item, Destination, Paths))
    {
        Row->SetStringField(TEXT("status"), TEXT("skipped"));
        Row->SetArrayField(TEXT("objectPaths"), Paths);
        return true;
    }
    const FString Package = Destination + TEXT("/") + FPaths::GetBaseFilename(Source);
    if (FPackageName::IsValidLongPackageName(Package)
        && (FPackageName::DoesPackageExist(Package) || FindPackage(nullptr, *Package)))
        return Fail(Row, TEXT("Name conflict. Choose another destination folder. Existing assets were preserved."));

    TStrongObjectPtr<UAssetImportTask> Task(NewObject<UAssetImportTask>());
    Task->Filename = Source;
    Task->DestinationPath = Destination;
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
        if (!Path.StartsWith(Destination + TEXT("/")) || !FPackageName::IsValidLongPackageName(LongName)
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
    FString Extension;
    if (Asset->IsA<UStaticMesh>() || Asset->IsA<USkeletalMesh>()) Extension = TEXT("fbx");
    else if (Asset->IsA<UTexture2D>()) Extension = TEXT("tga");
    else return Fail(Result, TEXT("Only StaticMesh, SkeletalMesh and Texture2D are supported for export"));
    const FString File = Folder / (Asset->GetName() + TEXT(".") + Extension);
    if (IFileManager::Get().DirectoryExists(*Folder) || !IFileManager::Get().MakeDirectory(*Folder, true))
        return Fail(Result, TEXT("Export directory unavailable"));
    TStrongObjectPtr<UAssetExportTask> Task(NewObject<UAssetExportTask>());
    Task->Object = Asset;
    Task->Filename = File;
    Task->bAutomated = true;
    Task->bPrompt = false;
    Task->bReplaceIdentical = false;
    Task->bWriteEmptyFiles = false;
    if (!UExporter::RunAssetExportTask(Task.Get()) || IFileManager::Get().FileSize(*File) <= 0)
        return Fail(Result, TEXT("Export failed. ") + FString::Join(Task->Errors, TEXT(" ")));
    Result->SetStringField(TEXT("output"), File);
    return true;
}
} // namespace

void FAssetForgeBridgeModule::StartupModule()
{
    if (IsRunningCommandlet() || IsRunningGame() || !FPaths::IsProjectFilePathSet()) return;
    Root = FPaths::ConvertRelativePathToFull(FPaths::ProjectSavedDir() / TEXT("AssetForgeBridge"));
    Session = FGuid::NewGuid().ToString(EGuidFormats::Digits).ToLower();
    if (!IFileManager::Get().MakeDirectory(*(Root / TEXT("inbox")), true)
        || !IFileManager::Get().MakeDirectory(*(Root / TEXT("outbox")), true)) return;
    TickHandle = FBridgeTicker::GetCoreTicker().AddTicker(
        FTickerDelegate::CreateRaw(this, &FAssetForgeBridgeModule::Tick), 0.4f);
    UE_LOG(LogAssetForgeBridge, Display, TEXT("AssetForge Bridge online at %s"), *Root);
}

void FAssetForgeBridgeModule::ShutdownModule()
{
    if (TickHandle.IsValid())
    {
        FBridgeTicker::GetCoreTicker().RemoveTicker(TickHandle);
        TickHandle.Reset();
        WriteStatus(false);
    }
}

void FAssetForgeBridgeModule::WriteStatus(bool bOnline) const
{
    FObject Status = MakeShared<FJsonObject>();
    Status->SetStringField(TEXT("schemaVersion"), TEXT("2"));
    Status->SetStringField(TEXT("bridgeVersion"), TEXT("0.2.0"));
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
    if (FPlatformTime::Seconds() >= NextHeartbeat)
    {
        WriteStatus(true);
        NextHeartbeat = FPlatformTime::Seconds() + 4.0;
    }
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
        else if (Op == TEXT("export"))
            bOk = ExportAsset(Cmd, Result, Root / TEXT("exports") / Id);
        else Fail(Result, TEXT("Unsupported operation"));
    }
    else Fail(Result, TEXT("Invalid command file"));
    Result->SetStringField(TEXT("operation"), Op);
    Result->SetBoolField(TEXT("ok"), bOk);
    Result->SetStringField(TEXT("completedAt"), FDateTime::UtcNow().ToIso8601());
    if (WriteJson(Output, Result)) IFileManager::Get().Delete(*Claimed);
    UE_LOG(LogAssetForgeBridge, Display, TEXT("AssetForge %s completed %s: %s"), *Op, *Id, bOk ? TEXT("ok") : TEXT("failed"));
}
