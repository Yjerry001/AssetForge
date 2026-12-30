#include "AssetForgeInternal.h"

#include "AssetRegistry/AssetRegistryModule.h"
#include "Engine/SkeletalMesh.h"
#include "Engine/StaticMesh.h"
#include "Engine/Texture2D.h"
#include "HAL/FileManager.h"
#include "Materials/MaterialInterface.h"
#include "Misc/FileHelper.h"
#include "Misc/PackageName.h"
#include "Misc/Paths.h"
#include "Misc/ObjectThumbnail.h"
#include "ObjectTools.h"
#include "Serialization/JsonSerializer.h"

namespace AssetForge
{
namespace
{
FString ClassOf(const FAssetData& Data)
{
#if ENGINE_MAJOR_VERSION >= 5 && ENGINE_MINOR_VERSION >= 1
    return Data.AssetClassPath.GetAssetName().ToString();
#else
    return Data.AssetClass.ToString();
#endif
}

FString ObjectPath(const FAssetData& Data)
{
#if ENGINE_MAJOR_VERSION >= 5 && ENGINE_MINOR_VERSION >= 1
    return Data.GetObjectPathString();
#else
    return Data.ObjectPath.ToString();
#endif
}

FString KindOf(const FString& Class)
{
    if (Class == TEXT("StaticMesh")) return TEXT("static_mesh");
    if (Class == TEXT("SkeletalMesh")) return TEXT("skeletal_mesh");
    if (Class.StartsWith(TEXT("Texture")) || Class == TEXT("VirtualTexture2D")) return TEXT("texture");
    if (Class == TEXT("SoundWave") || Class == TEXT("SoundCue") || Class.StartsWith(TEXT("MetaSound"))
        || Class == TEXT("SoundWaveProcedural") || Class == TEXT("SoundClass") || Class == TEXT("SoundMix")
        || Class == TEXT("SoundAttenuation")) return TEXT("audio");
    if (Class.EndsWith(TEXT("Blueprint"))) return TEXT("blueprint");
    if (Class.StartsWith(TEXT("Material")) || Class == TEXT("PhysicalMaterial")) return TEXT("material");
    if (Class == TEXT("World")) return TEXT("level");
    return TEXT("unreal");
}

bool CanConvert(const FString& Class)
{
    return Class == TEXT("StaticMesh") || Class == TEXT("SkeletalMesh")
        || Class == TEXT("Texture2D") || Class == TEXT("SoundWave");
}

// Preserve the saved on-disk package layout. Do not instantiate a world or compile
// arbitrary blueprint classes just to archive them. This is not a dependency migration.
bool Preserve(const FAssetData& Data, const FString& Root, FString& Relative, FString& Error)
{
    const FString Stem = Data.PackageName.ToString().Mid(6);
    const FString Source = FPaths::ConvertRelativePathToFull(FPaths::ProjectContentDir() / Stem);
    const FString Dest = TEXT("Unreal/Content") / Stem;
    IFileManager& Files = IFileManager::Get();
    if (!Files.MakeDirectory(*FPaths::GetPath(Root / Dest), true))
    {
        Error = TEXT("无法创建原包目录");
        return false;
    }
    for (const TCHAR* Ext : { TEXT(".uexp"), TEXT(".ubulk"), TEXT(".uptnl"), TEXT(".m.ubulk"),
                             TEXT(".uasset"), TEXT(".umap") })
    {
        if (!Files.FileExists(*(Source + Ext))) continue;
        const FString File = Dest + Ext;
        if (Files.Copy(*(Root / File), *(Source + Ext), false, false, false, nullptr) != COPY_OK)
        {
            Error = TEXT("无法复制 UE 包或伴随文件");
            return false;
        }
        if (File.EndsWith(TEXT(".uasset")) || File.EndsWith(TEXT(".umap"))) Relative = File;
    }
    if (!Relative.IsEmpty()) return true;
    Error = TEXT("找不到已保存的 UE 包");
    return false;
}

// Read a saved editor thumbnail without creating a render target or loading an
// entire model just to draw a card. Packages may legitimately have no thumbnail.
void CopyThumbnail(const FAssetData& Data, const FString& Output, const FObject& Row)
{
    FObjectThumbnail Image;
    if (!ThumbnailTools::LoadThumbnailFromPackage(Data, Image) || Image.IsEmpty()
        || Image.GetImageWidth() > 512 || Image.GetImageHeight() > 512) return;
    const TArray<uint8>& Bytes = Image.AccessCompressedImageData();
    if (Bytes.Num() < 8 || Bytes.Num() > 72 * 1024) return;
    FString Format;
    if (Bytes[0] == 0xff && Bytes[1] == 0xd8 && Bytes[2] == 0xff) Format = TEXT("jpg");
    else if (Bytes[0] == 0x89 && Bytes[1] == 'P' && Bytes[2] == 'N' && Bytes[3] == 'G') Format = TEXT("png");
    else return;
    const FString Cache = FPaths::GetPath(Output) / TEXT(".assetforge");
    const FString Preview = Cache / (FPaths::GetCleanFilename(Output) + TEXT(".") + Format);
    if (IFileManager::Get().MakeDirectory(*Cache, true) && !FPaths::FileExists(Preview)
        && FFileHelper::SaveArrayToFile(Bytes, *Preview))
        Row->SetStringField(TEXT("thumbnail"), Format);
}

struct FExtraction
{
    FObject Command;
    FObject Result;
    FString Root;
    FString Progress;
    FString Cancel;
    TArray<FAssetData> Work;
    TSet<FName> Queued;
    FValues Rows;
    TMap<FString, FString> TextureFiles;
    int32 Cursor = 0;
    int32 Converted = 0;
    int32 Archived = 0;
    int32 Failed = 0;
    int32 Warnings = 0;
    int32 Selected = 0;
    double LastProgress = 0;
    bool bDiscovered = false;

    FExtraction(const FObject& InCommand, const FObject& InResult, const FString& Outbox)
        : Command(InCommand), Result(InResult)
    {
        const FString Base = Outbox / Field(Command, TEXT("requestId"));
        Progress = Base + TEXT(".progress");
        Cancel = Base + TEXT(".cancel");
    }

    bool CheckTarget()
    {
        const FString Id = Field(Command, TEXT("requestId"));
        FString Stage = Field(Command, TEXT("outputRoot"));
        FPaths::NormalizeDirectoryName(Stage);
        const FString Parent = FPaths::GetPath(Stage);
        if (Stage.IsEmpty() || FPaths::IsRelative(Stage) || Stage.Contains(TEXT("/../")) || Stage.Contains(TEXT("/./"))
            || FPaths::GetCleanFilename(Stage) != Id || FPaths::GetCleanFilename(Parent) != TEXT(".assetforge")
            || FPaths::GetPath(Parent).Len() < 3)
            return Fail(Result, TEXT("请由 AssetForge 选择一个已注册的资产库"));
        const FString Marker = Stage / TEXT("target.json");
        FString Text;
        TSharedPtr<FJsonObject> Target;
        if (IFileManager::Get().FileSize(*Marker) > 4096 || !FFileHelper::LoadFileToString(Text, *Marker)
            || !FJsonSerializer::Deserialize(TJsonReaderFactory<>::Create(Text), Target) || !Target.IsValid()
            || Field(Target.ToSharedRef(), TEXT("requestId")) != Id
            || Field(Target.ToSharedRef(), TEXT("sessionId")) != Field(Command, TEXT("sessionId")))
            return Fail(Result, TEXT("资产库任务标记失效，请重新提取"));
        Root = Stage / TEXT("payload");
        if (FPaths::DirectoryExists(Root) || !IFileManager::Get().MakeDirectory(*Root, false))
            return Fail(Result, TEXT("任务目录已存在或不可写"));
        return true;
    }

    void Enqueue(const FAssetData& Data)
    {
        if (!Data.IsValid() || Data.IsRedirector() || Queued.Contains(Data.PackageName)
            || !Data.PackageName.ToString().StartsWith(TEXT("/Game/")) || !FPackageName::IsValidLongPackageName(Data.PackageName.ToString()))
            return;
        Queued.Add(Data.PackageName);
        Work.Add(Data);
    }

    bool Discover()
    {
        const FString Mode = Field(Command, TEXT("mode"));
        if (Mode != TEXT("all") && Mode != TEXT("static_mesh")) return Fail(Result, TEXT("未知的提取方式"));
        const FValues* Paths = nullptr;
        const bool bFolders = Command->HasField(TEXT("sourcePaths"));
        if (bFolders == Command->HasField(TEXT("assetPaths"))
            || !Command->TryGetArrayField(bFolders ? TEXT("sourcePaths") : TEXT("assetPaths"), Paths)
            || !Paths || Paths->IsEmpty() || Paths->Num() > 4096) return Fail(Result, TEXT("选区无效"));
        for (const auto& Entry : *Paths)
        {
            FString Path;
            if (!Entry->TryGetString(Path)) return Fail(Result, TEXT("无效的项目路径"));
            if (bFolders)
            {
                if (!GameFolder(Path)) return Fail(Result, TEXT("只支持 /Game 项目文件夹"));
                TArray<FAssetData> Items;
                Registry().GetAssetsByPath(FName(*Path), Items, true);
                for (const FAssetData& Data : Items)
                    if (Mode == TEXT("all") || ClassOf(Data) == TEXT("StaticMesh")) Enqueue(Data);
            }
            else
            {
                if (!Path.StartsWith(TEXT("/Game/")) || !FPackageName::IsValidObjectPath(Path))
                    return Fail(Result, TEXT("无效的项目对象路径"));
#if ENGINE_MAJOR_VERSION >= 5 && ENGINE_MINOR_VERSION >= 1
                FAssetData Data = Registry().GetAssetByObjectPath(FSoftObjectPath(Path));
#else
                FAssetData Data = Registry().GetAssetByObjectPath(FName(*Path));
#endif
                if (!Data.IsValid() || Data.IsRedirector()) return Fail(Result, TEXT("对象已移动或删除，请重新选择 ") + Path);
                if (Mode == TEXT("all") || ClassOf(Data) == TEXT("StaticMesh")) Enqueue(Data);
            }
        }
        if (Work.IsEmpty()) return Fail(Result, Mode == TEXT("all") ? TEXT("选区内没有可提取资产") : TEXT("选区内没有静态网格体"));
        Work.Sort([](const FAssetData& A, const FAssetData& B) { return A.PackageName.LexicalLess(B.PackageName); });
        Selected = Work.Num();
        bDiscovered = true;
        return true;
    }

    void AddSlot(UMaterialInterface* Material, FName SlotName, FValues& Slots, TSet<FString>& Refs)
    {
        FObject Slot = MakeShared<FJsonObject>();
        Slot->SetNumberField(TEXT("index"), Slots.Num());
        Slot->SetStringField(TEXT("slot"), SlotName.ToString());
        Slots.Add(MakeShared<FJsonValueObject>(Slot));
        if (!Material) return;
        Slot->SetStringField(TEXT("material"), Material->GetName());
        Slot->SetStringField(TEXT("path"), Material->GetPathName());
        Slot->SetBoolField(TEXT("twoSided"), Material->IsTwoSided());
        Slot->SetBoolField(TEXT("translucent"), Material->GetBlendMode() == BLEND_Translucent);
        TArray<UTexture*> Used;
        Material->GetUsedTextures(Used);
        // Property hints are incomplete (e.g. packed ORM or a static switch).
        // Decide whether the registry fallback is needed before adding the hints.
        const bool bNeedsRegistry = !Used.ContainsByPredicate([](const UTexture* T)
        {
            return T && T->IsA<UTexture2D>() && T->GetPathName().StartsWith(TEXT("/Game/"));
        });
        // Keep the graph's references for the common preview channels. A graph
        // with multiple inputs is still preserved as UE data, never baked here.
        const auto RecordChannel = [&](EMaterialProperty Property, const TCHAR* Key)
        {
            TArray<UTexture*> Chain;
            Material->GetTexturesInPropertyChain(Property, Chain, nullptr, nullptr);
            TArray<FString> Sources;
            for (UTexture* T : Chain)
                if (T && T->IsA<UTexture2D>() && T->IsAsset() && T->GetPathName().StartsWith(TEXT("/Game/")))
                {
                    Sources.AddUnique(T->GetPathName());
                    Used.AddUnique(T);
                }
            Sources.Sort();
            FValues Values;
            for (const FString& Source : Sources) Values.Add(MakeShared<FJsonValueString>(Source));
            if (!Values.IsEmpty()) Slot->SetArrayField(Key, Values);
        };
        RecordChannel(MP_BaseColor, TEXT("baseColor"));
        RecordChannel(MP_Normal, TEXT("normal"));
        RecordChannel(MP_Roughness, TEXT("roughness"));
        RecordChannel(MP_Metallic, TEXT("metallic"));
        RecordChannel(MP_AmbientOcclusion, TEXT("occlusion"));
        TArray<FAssetData> Textures;
        for (UTexture* Texture : Used)
        {
            if (Texture && Texture->IsA<UTexture2D>() && Texture->IsAsset() && Texture->GetPathName().StartsWith(TEXT("/Game/")))
                Textures.Emplace(Texture);
        }
        // Some materials have no compiled permutation yet, notably under NullRHI.
        // Traverse only project material/function dependencies, never the entire project.
        if (bNeedsRegistry)
        {
            TArray<FName> Stack{Material->GetOutermost()->GetFName()};
            TSet<FName> Seen;
            while (!Stack.IsEmpty())
            {
                const FName Package = Stack.Pop();
                if (Seen.Contains(Package)) continue;
                Seen.Add(Package);
                TArray<FName> Dependencies;
                Registry().GetDependencies(Package, Dependencies);
                for (const FName Dep : Dependencies)
                {
                    if (!Dep.ToString().StartsWith(TEXT("/Game/"))) continue;
                    TArray<FAssetData> Objects;
                    Registry().GetAssetsByPackageName(Dep, Objects);
                    for (const FAssetData& Data : Objects)
                    {
                        if (ClassOf(Data) == TEXT("Texture2D")) Textures.Add(Data);
                        else if (ClassOf(Data).StartsWith(TEXT("Material"))) Stack.Add(Dep);
                    }
                }
            }
        }
        Textures.Sort([](const FAssetData& A, const FAssetData& B) { return A.PackageName.LexicalLess(B.PackageName); });
        FValues Names;
        TSet<FString> Local;
        for (const FAssetData& Data : Textures)
        {
            const FString Name = ObjectPath(Data);
            if (Local.Contains(Name)) continue;
            Local.Add(Name);
            Refs.Add(Name);
            Enqueue(Data);
            Names.Add(MakeShared<FJsonValueString>(Name));
        }
        Slot->SetArrayField(TEXT("references"), Names);
    }

    void ExtractOne(const FAssetData& Data)
    {
        const FString Class = ClassOf(Data);
        const FString Kind = KindOf(Class);
        const FString Path = ObjectPath(Data);
        FObject Row = MakeShared<FJsonObject>();
        Rows.Add(MakeShared<FJsonValueObject>(Row));
        Row->SetStringField(TEXT("assetPath"), Path);
        Row->SetStringField(TEXT("ueClass"), Class);
        Row->SetStringField(TEXT("kind"), Kind);
        const FString Relative = Data.PackageName.ToString().Mid(6);
        const FString Source = FPaths::ProjectContentDir() / (Relative + (Kind == TEXT("level") ? TEXT(".umap") : TEXT(".uasset")));
        Row->SetStringField(TEXT("sourceRevision"), IFileManager::Get().GetTimeStamp(*Source).ToIso8601()
            + TEXT("-") + LexToString(IFileManager::Get().FileSize(*Source)));
        FString File, Error;
        if (CanConvert(Class))
        {
            UObject* Object = Data.GetAsset();
            const FString Folder = Kind == TEXT("texture") ? TEXT("Textures")
                : Kind == TEXT("audio") ? TEXT("Audio") : TEXT("Meshes");
            const FString Sub = Folder / FPaths::GetPath(Relative);
            FString Output;
            if (ExportObjectFile(Object, Root / Sub, Output, Error))
            {
                File = Sub / FPaths::GetCleanFilename(Output);
                ++Converted;
                Row->SetStringField(TEXT("status"), TEXT("exported"));
                if (Kind == TEXT("texture")) TextureFiles.Add(Path, File);
                if (Kind == TEXT("static_mesh") || Kind == TEXT("skeletal_mesh"))
                {
                    FValues Slots;
                    TSet<FString> Refs;
                    if (UStaticMesh* Mesh = Cast<UStaticMesh>(Object))
                        for (const FStaticMaterial& M : Mesh->GetStaticMaterials()) AddSlot(M.MaterialInterface, M.MaterialSlotName, Slots, Refs);
                    if (USkeletalMesh* Mesh = Cast<USkeletalMesh>(Object))
                        for (const FSkeletalMaterial& M : Mesh->GetMaterials()) AddSlot(M.MaterialInterface, M.MaterialSlotName, Slots, Refs);
                    Row->SetArrayField(TEXT("slots"), Slots);
                    Row->SetNumberField(TEXT("referenceCount"), Refs.Num());
                }
            }
            else
            {
                Row->SetStringField(TEXT("warning"), TEXT("源格式转换失败，尝试保留 UE 原包。") + Error);
                ++Warnings;
            }
        }
        if (File.IsEmpty())
        {
            if (Preserve(Data, Root, File, Error))
            {
                ++Archived;
                Row->SetStringField(TEXT("status"), TEXT("preserved"));
            }
            else
            {
                ++Failed;
                Row->SetStringField(TEXT("status"), TEXT("failed"));
                Row->SetStringField(TEXT("error"), Error);
                return;
            }
        }
        CopyThumbnail(Data, Root / File, Row);
        Row->SetStringField(TEXT("libraryRelative"), File);
        Row->SetStringField(TEXT("format"), FPaths::GetExtension(File).ToLower());
        Row->SetNumberField(TEXT("bytes"), static_cast<double>(IFileManager::Get().FileSize(*(Root / File))));
    }

    void Finish()
    {
        // Resolve only successful conversions. A shared texture belongs to every referring mesh.
        for (const auto& Value : Rows)
        {
            const TSharedPtr<FJsonObject> Row = Value->AsObject();
            const FValues* Slots = nullptr;
            if (!Row->TryGetArrayField(TEXT("slots"), Slots)) continue;
            FValues All;
            TSet<FString> Seen;
            for (const auto& SlotValue : *Slots)
            {
                const TSharedPtr<FJsonObject> Slot = SlotValue->AsObject();
                const FValues* Refs = nullptr;
                if (!Slot->TryGetArrayField(TEXT("references"), Refs)) continue;
                FValues Paths;
                for (const auto& Ref : *Refs)
                    if (const FString* Relative = TextureFiles.Find(Ref->AsString()))
                    {
                        auto Item = MakeShared<FJsonValueString>(*Relative);
                        Paths.Add(Item);
                        if (!Seen.Contains(*Relative)) All.Add(Item);
                        Seen.Add(*Relative);
                    }
                Slot->SetArrayField(TEXT("textures"), Paths);
                for (const TCHAR* Channel : { TEXT("baseColor"), TEXT("normal"), TEXT("roughness"), TEXT("metallic"), TEXT("occlusion") })
                {
                    const FValues* Sources = nullptr;
                    if (!Slot->TryGetArrayField(Channel, Sources)) continue;
                    FValues Mapped;
                    for (const auto& Texture : *Sources)
                        if (const FString* Name = TextureFiles.Find(Texture->AsString()))
                            Mapped.Add(MakeShared<FJsonValueString>(*Name));
                    Slot->SetArrayField(Channel, Mapped);
                }
            }
            Row->SetArrayField(TEXT("textures"), All);
        }
        FObject Manifest = MakeShared<FJsonObject>();
        Manifest->SetStringField(TEXT("schemaVersion"), TEXT("3"));
        Manifest->SetStringField(TEXT("engineVersion"), EngineVersion());
        Manifest->SetStringField(TEXT("mode"), Field(Command, TEXT("mode")));
        const TCHAR* Key = Command->HasField(TEXT("sourcePaths")) ? TEXT("sourcePaths") : TEXT("assetPaths");
        Manifest->SetArrayField(Key, Command->GetArrayField(Key));
        Manifest->SetArrayField(TEXT("assets"), Rows);
        for (const FObject& Summary : {Manifest, Result})
        {
            Summary->SetNumberField(TEXT("selected"), Selected);
            Summary->SetNumberField(TEXT("total"), Work.Num());
            Summary->SetNumberField(TEXT("directExports"), Converted);
            Summary->SetNumberField(TEXT("preservedPackages"), Archived);
            Summary->SetNumberField(TEXT("failed"), Failed);
            Summary->SetNumberField(TEXT("warnings"), Warnings);
        }
        if (!WriteJson(Root / TEXT("assetforge-export-manifest.json"), Manifest))
            Fail(Result, TEXT("无法发布提取清单"));
        else if (Failed || Warnings) Fail(Result, TEXT("部分对象未转换，详见提取清单"));
    }

    bool Step()
    {
        if (FPaths::FileExists(Cancel))
        {
            Result->SetBoolField(TEXT("cancelled"), true);
            Fail(Result, TEXT("已取消提取"));
            return true;
        }
        if (!bDiscovered)
        {
            if (Registry().IsLoadingAssets()) return false;
            if (!Discover()) return true;
        }
        const double Start = FPlatformTime::Seconds();
        do
        {
            // Enqueue can reallocate Work, so copy the metadata before expanding dependencies.
            const FAssetData Data = Work[Cursor++];
            ExtractOne(Data);
        } while (Cursor < Work.Num() && FPlatformTime::Seconds() - Start < 0.012);
        if (Cursor == Work.Num())
        {
            Finish();
            IFileManager::Get().Delete(*Progress);
            return true;
        }
        if (Start - LastProgress > 0.5)
        {
            LastProgress = Start;
            FObject Update = MakeShared<FJsonObject>();
            Update->SetNumberField(TEXT("done"), Cursor);
            Update->SetNumberField(TEXT("total"), Work.Num());
            Update->SetStringField(TEXT("current"), Work[Cursor].AssetName.ToString());
            WriteJson(Progress, Update, true);
        }
        return false;
    }
};
}

TFunction<bool()> BeginExtraction(const FObject& Command, const FObject& Result, const FString& Outbox)
{
    auto Job = MakeShared<FExtraction>(Command, Result, Outbox);
    if (!Job->CheckTarget()) return nullptr;
    return [Job]() { return Job->Step(); };
}
}
