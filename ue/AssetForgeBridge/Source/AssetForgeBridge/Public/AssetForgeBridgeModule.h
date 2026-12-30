#pragma once

#include "CoreMinimal.h"
#include "Containers/Ticker.h"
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

    FString Root;
    FString Session;
    double NextHeartbeat = 0.0;
    bool bBusy = false;
#if ENGINE_MAJOR_VERSION >= 5
    FTSTicker::FDelegateHandle TickHandle;
#else
    FDelegateHandle TickHandle;
#endif
};
