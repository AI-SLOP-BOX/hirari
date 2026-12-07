// Hirari ARA SDK probe TU.
//
// Compiles the vendored Celemony ARA_API headers (Apache-2.0, see
// third_party/ARA_SDK) into the bridge so the host integration builds
// against the real SDK surface. The version numbers come from
// ARA_Version.cmake via build.rs defines; the probe zero-initializes
// the two versioned structs every ARA host must hand to a plug-in
// factory and verifies their structSize plumbing.
#include "ARAInterface.h"

#include <cstddef>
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

// Layout facts the Rust host mirrors are checked against at runtime.
uint32_t hirari_ara_factory_offset_lowest() {
    return static_cast<uint32_t>(offsetof(ARA::ARAFactory, lowestSupportedApiGeneration));
}
uint32_t hirari_ara_factory_offset_highest() {
    return static_cast<uint32_t>(offsetof(ARA::ARAFactory, highestSupportedApiGeneration));
}
uint32_t hirari_ara_factory_offset_factory_id() {
    return static_cast<uint32_t>(offsetof(ARA::ARAFactory, factoryID));
}
uint32_t hirari_ara_factory_offset_initialize() {
    return static_cast<uint32_t>(offsetof(ARA::ARAFactory, initializeARAWithConfiguration));
}
uint32_t hirari_ara_factory_offset_uninitialize() {
    return static_cast<uint32_t>(offsetof(ARA::ARAFactory, uninitializeARA));
}
uint32_t hirari_ara_factory_size() {
    return static_cast<uint32_t>(sizeof(ARA::ARAFactory));
}
uint32_t hirari_ara_config_offset_desired() {
    return static_cast<uint32_t>(offsetof(ARA::ARAInterfaceConfiguration, desiredApiGeneration));
}
uint32_t hirari_ara_config_offset_assert() {
    return static_cast<uint32_t>(offsetof(ARA::ARAInterfaceConfiguration, assertFunctionAddress));
}
uint32_t hirari_ara_config_min_size() {
    return static_cast<uint32_t>(ARA::kARAInterfaceConfigurationMinSize);
}
uint32_t hirari_ara_host_instance_size() {
    return static_cast<uint32_t>(sizeof(ARA::ARADocumentControllerHostInstance));
}
uint32_t hirari_ara_host_instance_offset_audio_interface() {
    return static_cast<uint32_t>(offsetof(ARA::ARADocumentControllerHostInstance, audioAccessControllerInterface));
}
uint32_t hirari_ara_host_instance_offset_archiving_interface() {
    return static_cast<uint32_t>(offsetof(ARA::ARADocumentControllerHostInstance, archivingControllerInterface));
}
uint32_t hirari_ara_host_instance_offset_content_interface() {
    return static_cast<uint32_t>(offsetof(ARA::ARADocumentControllerHostInstance, contentAccessControllerInterface));
}
uint32_t hirari_ara_host_instance_offset_model_interface() {
    return static_cast<uint32_t>(offsetof(ARA::ARADocumentControllerHostInstance, modelUpdateControllerInterface));
}
uint32_t hirari_ara_host_instance_offset_playback_interface() {
    return static_cast<uint32_t>(offsetof(ARA::ARADocumentControllerHostInstance, playbackControllerInterface));
}
uint32_t hirari_ara_generation_2_0_final() {
    return static_cast<uint32_t>(ARA::kARAAPIGeneration_2_0_Final);
}

} // extern "C"
