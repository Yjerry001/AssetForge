#pragma once

#include "CoreMinimal.h"
#include "Modules/ModuleInterface.h"

class FAssetForgeBridgeModule final : public IModuleInterface
{
public:
    virtual void StartupModule() override;
    virtual void ShutdownModule() override;

private:
    bool Tick(float DeltaSeconds);
    void ProcessPendingCommands();
    void ProcessCommandFile(const FString& CommandFile);
    void WriteResponse(const FString& RequestId, const TSharedPtr<class FJsonObject>& Response) const;
    void WriteStatus() const;

    FString BridgeRoot;
    FString InboxDirectory;
    FString OutboxDirectory;
    FDelegateHandle TickHandle;
};
