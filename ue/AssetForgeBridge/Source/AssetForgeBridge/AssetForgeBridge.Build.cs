using UnrealBuildTool;

public class AssetForgeBridge : ModuleRules
{
    public AssetForgeBridge(ReadOnlyTargetRules Target) : base(Target)
    {
        PCHUsage = PCHUsageMode.UseExplicitOrSharedPCHs;

        PublicDependencyModuleNames.AddRange(new[]
        {
            "Core",
            "CoreUObject",
            "Engine"
        });

        PrivateDependencyModuleNames.AddRange(new[]
        {
            "AssetTools",
            "Json",
            "JsonUtilities",
            "Projects",
            "UnrealEd"
        });
    }
}
