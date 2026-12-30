#pragma once

#include "CoreMinimal.h"
#include "ContentBrowserDelegates.h"
#include "Containers/Ticker.h"
#include "Framework/MultiBox/MultiBoxBuilder.h"
#include "Framework/MultiBox/MultiBoxExtender.h"
#include "Modules/ModuleInterface.h"

class FAssetForgeBridgeModule final : public IModuleInterface
{
public:
    virtual void StartupModule() override;
    virtual void ShutdownModule() override;

private:
    bool Tick(float DeltaSeconds);
    void ProcessCommand(const FString& Name);
    void WriteStatus(bool bOnline) const;
    void RegisterContentBrowserMenus();
    void RemoveContentBrowserMenus();
    TSharedRef<FExtender> ExtendAssetContextMenu(const TArray<FAssetData>& SelectedAssets);
    TSharedRef<FExtender> ExtendPathContextMenu(const TArray<FString>& SelectedPaths);
    void AddImportEntries(FMenuBuilder& MenuBuilder, FString Destination);
    void ImportFromDialog(FString Destination, bool bFolder, bool bLink);
    void QueueSourceImports(const TArray<TPair<FString, FString>>& Sources);
    bool QueueSourceImportBatch(const TArray<TPair<FString, FString>>& Sources);
    void QueueLinkImports(const TArray<TPair<FString, FString>>& Sources);
    bool QueueLinkImportBatch(const TArray<TPair<FString, FString>>& Sources);
    void OpenAssetForge() const;

    FString Root;
    FString Session;
    double NextHeartbeat = 0.0;
    bool bBusy = false;
    FContentBrowserMenuExtender_SelectedAssets AssetMenuDelegate;
    FContentBrowserMenuExtender_SelectedPaths PathMenuDelegate;
    FDelegateHandle AssetMenuDelegateHandle;
    FDelegateHandle PathMenuDelegateHandle;
#if ENGINE_MAJOR_VERSION >= 5
    FTSTicker::FDelegateHandle TickHandle;
#else
    FDelegateHandle TickHandle;
#endif
};
