// Sine instrument fixture ids (mirrors the adelay sample layout).
#pragma once

#include "pluginterfaces/base/funknown.h"

namespace Steinberg {
namespace Vst {

enum {
	kLevelId = 100
};

// unique class ids (generated ad-hoc; a fixture only needs stability)
static DECLARE_UID (SineProcessorUID, 0x1F5A2C11, 0x9B3E4D70, 0x84C2A65E, 0x27D90B41);
static DECLARE_UID (SineControllerUID, 0x2C6B3D22, 0xA14F5E81, 0x95D3B76F, 0x38EA1C52);

} // namespace Vst
} // namespace Steinberg
