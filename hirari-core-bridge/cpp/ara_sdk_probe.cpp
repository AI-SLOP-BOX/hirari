// Hirari ARA SDK probe TU.
//
// Compiles the vendored Celemony ARA_API headers (Apache-2.0, see
// third_party/ARA_SDK) into the bridge so the host integration builds
// against the real SDK surface. The version numbers come from
// ARA_Version.cmake via build.rs defines; the probe zero-initializes
// the two versioned structs every ARA host must hand to a plug-in
// factory and verifies their structSize plumbing.
#include "ARAInterface.h"

#include <cstdint>

#ifndef HIRARI_ARA_SDK_MAJOR
#define HIRARI_ARA_SDK_MAJOR 0
#endif
#ifndef HIRARI_ARA_SDK_MINOR
#define HIRARI_ARA_SDK_MINOR 0
#endif
#ifndef HIRARI_ARA_SDK_PATCH
#define HIRARI_ARA_SDK_PATCH 0
#endif

static_assert(sizeof(ARA::ARAFactory) > sizeof(ARA::ARASize), "ARAFactory must carry structSize plus members");
static_assert(sizeof(ARA::ARAInterfaceConfiguration) >= sizeof(ARA::ARASize) + sizeof(ARA::ARAAPIGeneration),
              "ARAInterfaceConfiguration layout");

extern "C" {

uint32_t hirari_ara_sdk_packed_version() {
    return (static_cast<uint32_t>(HIRARI_ARA_SDK_MAJOR) << 16) |
           (static_cast<uint32_t>(HIRARI_ARA_SDK_MINOR) << 8) |
           static_cast<uint32_t>(HIRARI_ARA_SDK_PATCH);
}

int hirari_ara_sdk_probe() {
    ARA::ARAFactory factory{};
    factory.structSize = sizeof(factory);
    ARA::ARAInterfaceConfiguration configuration{};
    configuration.structSize = sizeof(configuration);
    const bool factory_ok = factory.structSize == sizeof(factory) &&
                            factory.lowestSupportedApiGeneration <= factory.highestSupportedApiGeneration;
    const bool configuration_ok = configuration.structSize == sizeof(configuration);
    return (factory_ok && configuration_ok) ? 1 : 0;
}

} // extern "C"
