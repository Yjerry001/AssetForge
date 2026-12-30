#pragma once

#include "CoreMinimal.h"
#include "Dom/JsonObject.h"

class IAssetRegistry;

namespace AssetForge
{
using FObject = TSharedRef<FJsonObject>;
using FValues = TArray<TSharedPtr<FJsonValue>>;

FString Field(const FObject& Obj, const TCHAR* Name);
bool WriteJson(const FString& File, const FObject& Obj, bool bReplace = false);
bool GameFolder(const FString& Path);
FString EngineVersion();
bool Fail(const FObject& Result, const FString& Reason);
IAssetRegistry& Registry();
bool ExportObjectFile(UObject* Asset, const FString& Folder, FString& Output, FString& Error);

// Runs on the game thread. No UObjects or rendering resources are retained between slices.
TFunction<bool()> BeginExtraction(const FObject& Command, const FObject& Result, const FString& Outbox);
}
