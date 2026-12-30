#include "AssetForgeBridgeModule.h"

#include "AssetToolsModule.h"
#include "AssetImportTask.h"
#include "HAL/FileManager.h"
#include "Misc/DateTime.h"
#include "Misc/EngineVersion.h"
#include "Misc/FileHelper.h"
#include "Misc/Paths.h"
#include "Modules/ModuleManager.h"
#include "Serialization/JsonReader.h"
#include "Serialization/JsonSerializer.h"
#include "UObject/UObjectGlobals.h"

DEFINE_LOG_CATEGORY_STATIC(LogAssetForgeBridge, Log, All);

IMPLEMENT_MODULE(FAssetForgeBridgeModule, AssetForgeBridge)

namespace AssetForgeBridgePrivate
{
    constexpr float PollIntervalSeconds = 0.5f;
    constexpr int32 MaxCommandsPerTick = 4;

    FString GetString(const TSharedPtr<FJsonObject>& Object, const TCHAR* FieldName, const FString& DefaultValue = FString())
    {
        FString Value;
        return Object.IsValid() && Object->TryGetStringField(FieldName, Value) ? Value : DefaultValue;
    }

    bool GetBool(const TSharedPtr<FJsonObject>& Object, const TCHAR* FieldName, bool DefaultValue)
    {
        bool Value = DefaultValue;
        return Object.IsValid() && Object->TryGetBoolField(FieldName, Value) ? Value : DefaultValue;
    }

    TSharedPtr<FJsonObject> MakeResponse(const FString& RequestId, const FString& Operation, bool bOk)
    {
        TSharedPtr<FJsonObject> Response = MakeShared<FJsonObject>();
        Response->SetStringField(TEXT("schemaVersion"), TEXT("1"));
        Response->SetStringField(TEXT("requestId"), RequestId);
        Response->SetStringField(TEXT("operation"), Operation);
        Response->SetBoolField(TEXT("ok"), bOk);
        Response->SetStringField(TEXT("completedAt"), FDateTime::UtcNow().ToIso8601());
        return Response;
    }
}

void FAssetForgeBridgeModule::StartupModule()
{
    BridgeRoot = FPaths::Combine(FPaths::ProjectSavedDir(), TEXT("AssetForgeBridge"));
    InboxDirectory = FPaths::Combine(BridgeRoot, TEXT("inbox"));
    OutboxDirectory = FPaths::Combine(BridgeRoot, TEXT("outbox"));

    IFileManager::Get().MakeDirectory(*InboxDirectory, true);
    IFileManager::Get().MakeDirectory(*OutboxDirectory, true);
    WriteStatus();

    TickHandle = FTSTicker::GetCoreTicker().AddTicker(
        FTickerDelegate::CreateRaw(this, &FAssetForgeBridgeModule::Tick),
        AssetForgeBridgePrivate::PollIntervalSeconds);

    UE_LOG(LogAssetForgeBridge, Log, TEXT("AssetForge Bridge started at %s"), *BridgeRoot);
}

void FAssetForgeBridgeModule::ShutdownModule()
{
    if (TickHandle.IsValid())
    {
        FTSTicker::GetCoreTicker().RemoveTicker(TickHandle);
        TickHandle.Reset();
    }
}

bool FAssetForgeBridgeModule::Tick(float DeltaSeconds)
{
    ProcessPendingCommands();
    return true;
}

void FAssetForgeBridgeModule::ProcessPendingCommands()
{
    TArray<FString> CommandFiles;
    IFileManager::Get().FindFiles(CommandFiles, *FPaths::Combine(InboxDirectory, TEXT("*.json")), true, false);
    CommandFiles.Sort();

    const int32 Count = FMath::Min(CommandFiles.Num(), AssetForgeBridgePrivate::MaxCommandsPerTick);
    for (int32 Index = 0; Index < Count; ++Index)
    {
        ProcessCommandFile(FPaths::Combine(InboxDirectory, CommandFiles[Index]));
    }
}

void FAssetForgeBridgeModule::ProcessCommandFile(const FString& CommandFile)
{
    FString CommandText;
    if (!FFileHelper::LoadFileToString(CommandText, *CommandFile))
    {
        return;
    }

    TSharedPtr<FJsonObject> Command;
    const TSharedRef<TJsonReader<>> Reader = TJsonReaderFactory<>::Create(CommandText);
    if (!FJsonSerializer::Deserialize(Reader, Command) || !Command.IsValid())
    {
        UE_LOG(LogAssetForgeBridge, Warning, TEXT("Invalid command JSON: %s"), *CommandFile);
        IFileManager::Get().Delete(*CommandFile);
        return;
    }

    const FString RequestId = AssetForgeBridgePrivate::GetString(Command, TEXT("requestId"), FPaths::GetBaseFilename(CommandFile));
    const FString Operation = AssetForgeBridgePrivate::GetString(Command, TEXT("operation"));
    TSharedPtr<FJsonObject> Response = AssetForgeBridgePrivate::MakeResponse(RequestId, Operation, false);
    bool bSucceeded = false;

    if (Operation.Equals(TEXT("ping"), ESearchCase::IgnoreCase))
    {
        bSucceeded = true;
        Response->SetStringField(TEXT("engineVersion"), FEngineVersion::Current().ToString());
        Response->SetStringField(TEXT("projectDirectory"), FPaths::ProjectDir());
        Response->SetStringField(TEXT("bridgeVersion"), TEXT("0.1.0"));
    }
    else if (Operation.Equals(TEXT("import"), ESearchCase::IgnoreCase))
    {
        const TArray<TSharedPtr<FJsonValue>>* SourceValues = nullptr;
        const FString DestinationPath = AssetForgeBridgePrivate::GetString(Command, TEXT("destinationPath"), TEXT("/Game/AssetForge"));
        if (Command->TryGetArrayField(TEXT("sourceFiles"), SourceValues) && SourceValues && DestinationPath.StartsWith(TEXT("/Game")))
        {
            TArray<UAssetImportTask*> Tasks;
            for (const TSharedPtr<FJsonValue>& SourceValue : *SourceValues)
            {
                const FString SourceFile = SourceValue.IsValid() ? SourceValue->AsString() : FString();
                if (SourceFile.IsEmpty())
                {
                    continue;
                }

                UAssetImportTask* Task = NewObject<UAssetImportTask>();
                Task->Filename = SourceFile;
                Task->DestinationPath = DestinationPath;
                Task->bAutomated = true;
                Task->bSave = AssetForgeBridgePrivate::GetBool(Command, TEXT("save"), true);
                Task->bReplaceExisting = AssetForgeBridgePrivate::GetBool(Command, TEXT("replaceExisting"), false);
                Tasks.Add(Task);
            }

            if (Tasks.Num() > 0)
            {
                FAssetToolsModule& AssetToolsModule = FModuleManager::LoadModuleChecked<FAssetToolsModule>(TEXT("AssetTools"));
                AssetToolsModule.Get().ImportAssetTasks(Tasks);
                bSucceeded = true;
                Response->SetStringField(TEXT("destinationPath"), DestinationPath);
                Response->SetNumberField(TEXT("taskCount"), Tasks.Num());
            }
        }
    }
    else if (Operation.Equals(TEXT("export"), ESearchCase::IgnoreCase))
    {
        const TArray<TSharedPtr<FJsonValue>>* AssetValues = nullptr;
        const FString ExportPath = AssetForgeBridgePrivate::GetString(Command, TEXT("exportPath"));
        if (Command->TryGetArrayField(TEXT("assetPaths"), AssetValues) && AssetValues && !ExportPath.IsEmpty())
        {
            TArray<FString> AssetPaths;
            for (const TSharedPtr<FJsonValue>& AssetValue : *AssetValues)
            {
                const FString AssetPath = AssetValue.IsValid() ? AssetValue->AsString() : FString();
                if (AssetPath.StartsWith(TEXT("/Game")))
                {
                    AssetPaths.Add(AssetPath);
                }
            }

            if (AssetPaths.Num() > 0)
            {
                FAssetToolsModule& AssetToolsModule = FModuleManager::LoadModuleChecked<FAssetToolsModule>(TEXT("AssetTools"));
                AssetToolsModule.Get().ExportAssets(AssetPaths, ExportPath);
                bSucceeded = true;
                Response->SetStringField(TEXT("exportPath"), ExportPath);
                Response->SetNumberField(TEXT("assetCount"), AssetPaths.Num());
            }
        }
    }

    if (!bSucceeded)
    {
        Response->SetStringField(TEXT("error"), TEXT("Unsupported operation or invalid parameters"));
    }
    Response->SetBoolField(TEXT("ok"), bSucceeded);
    WriteResponse(RequestId, Response);
    IFileManager::Get().Delete(*CommandFile);
}

void FAssetForgeBridgeModule::WriteResponse(const FString& RequestId, const TSharedPtr<FJsonObject>& Response) const
{
    FString ResponseText;
    const TSharedRef<TJsonWriter<>> Writer = TJsonWriterFactory<>::Create(&ResponseText);
    FJsonSerializer::Serialize(Response.ToSharedRef(), Writer);

    const FString FinalPath = FPaths::Combine(OutboxDirectory, RequestId + TEXT(".json"));
    const FString TemporaryPath = FinalPath + TEXT(".tmp");
    FFileHelper::SaveStringToFile(ResponseText, *TemporaryPath);
    IFileManager::Get().Move(*FinalPath, *TemporaryPath, true, true, false, true);
}

void FAssetForgeBridgeModule::WriteStatus() const
{
    TSharedPtr<FJsonObject> Status = MakeShared<FJsonObject>();
    Status->SetStringField(TEXT("schemaVersion"), TEXT("1"));
    Status->SetStringField(TEXT("bridgeVersion"), TEXT("0.1.0"));
    Status->SetStringField(TEXT("engineVersion"), FEngineVersion::Current().ToString());
    Status->SetStringField(TEXT("projectDirectory"), FPaths::ProjectDir());
    Status->SetStringField(TEXT("bridgeRoot"), BridgeRoot);

    FString StatusText;
    const TSharedRef<TJsonWriter<>> Writer = TJsonWriterFactory<>::Create(&StatusText);
    FJsonSerializer::Serialize(Status.ToSharedRef(), Writer);
    FFileHelper::SaveStringToFile(StatusText, *FPaths::Combine(BridgeRoot, TEXT("status.json")));
}
