#!/bin/sh
# Builds the UI-less VST3 fixture plugins the worker smoke tests host.
# Usage: HIRARI_VST3_SDK=~/vst3sdk ./build.sh [out-dir]   (default /tmp/vst3fix)
# The adelay fixture comes from the SDK samples; the sine instrument is
# this directory's own sources. Output layout: <name>.vst3/Contents/<arch>-linux/<name>.so
set -e
SDK="${HIRARI_VST3_SDK:?set HIRARI_VST3_SDK to the VST3 SDK checkout}"
OUT="${1:-/tmp/vst3fix}"
SRC="$(cd "$(dirname "$0")" && pwd)"
ARCH="$(uname -m)"

CORE_TUS="
  $SDK/public.sdk/source/main/linuxmain.cpp
  $SDK/public.sdk/source/main/pluginfactory.cpp
  $SDK/public.sdk/source/main/moduleinit.cpp
  $SDK/public.sdk/source/vst/vstcomponent.cpp
  $SDK/public.sdk/source/vst/vstcomponentbase.cpp
  $SDK/public.sdk/source/vst/vsteditcontroller.cpp
  $SDK/public.sdk/source/vst/vstbus.cpp
  $SDK/public.sdk/source/vst/vstparameters.cpp
  $SDK/public.sdk/source/vst/vstpresetfile.cpp
  $SDK/public.sdk/source/vst/vstinitiids.cpp
  $SDK/public.sdk/source/vst/vstaudioeffect.cpp
  $SDK/public.sdk/source/vst/utility/testing.cpp
  $SDK/public.sdk/source/common/commoniids.cpp
  $SDK/public.sdk/source/common/commonstringconvert.cpp
  $SDK/public.sdk/source/common/memorystream.cpp
  $SDK/public.sdk/source/common/pluginview.cpp
  $SDK/pluginterfaces/base/funknown.cpp
  $SDK/pluginterfaces/base/coreiids.cpp
  $SDK/pluginterfaces/base/conststringtable.cpp
  $SDK/pluginterfaces/base/ustring.cpp
  $SDK/base/source/baseiids.cpp
  $SDK/base/source/fbuffer.cpp
  $SDK/base/source/fdebug.cpp
  $SDK/base/source/fdynlib.cpp
  $SDK/base/source/fobject.cpp
  $SDK/base/source/fstreamer.cpp
  $SDK/base/source/fstring.cpp
  $SDK/base/source/timer.cpp
  $SDK/base/source/updatehandler.cpp
  $SDK/base/thread/source/fcondition.cpp
  $SDK/base/thread/source/flock.cpp
"

mkdir -p "$OUT/inc" "$OUT/hirarisine.vst3/Contents/$ARCH-linux"
# The SDK samples generate projectversion.h from cmake; the fixture needs
# only static version strings.
cat > "$OUT/inc/projectversion.h" <<'EOF'
#define MAJOR_VERSION_STR "1"
#define MAJOR_VERSION_INT 1
#define SUB_VERSION_STR "0"
#define SUB_VERSION_INT 0
#define RELEASE_NUMBER_STR "0"
#define RELEASE_NUMBER_INT 0
#define BUILD_NUMBER_STR "0"
#define BUILD_NUMBER_INT 0
#define FULL_VERSION_STR "1.0.0.0"
#define VERSION_STR  "1.0.0.0"
EOF

g++ -shared -fPIC -std=c++17 -DRELEASE=1 -I"$SDK" -I"$OUT/inc" \
  "$SRC/sine_processor.cpp" "$SRC/sine_controller.cpp" "$SRC/sine_factory.cpp" \
  $CORE_TUS \
  -o "$OUT/hirarisine.vst3/Contents/$ARCH-linux/hirarisine.so"

# adelay: an effect-class fixture (load/render/state) from the SDK samples.
mkdir -p "$OUT/adelay.vst3/Contents/$ARCH-linux"
A="$SDK/public.sdk/samples/vst/adelay/source"
g++ -shared -fPIC -std=c++17 -DRELEASE=1 -I"$SDK" -I"$OUT/inc" \
  "$A/adelaycontroller.cpp" "$A/adelayprocessor.cpp" "$A/factory.cpp" \
  $CORE_TUS \
  -o "$OUT/adelay.vst3/Contents/$ARCH-linux/adelay.so"

# gui: sine processor + controller with a real X11 editor view
# (Linux only; links libX11). Used to verify sandboxed editor attach.
if [ "$(uname)" = Linux ]; then
  mkdir -p "$OUT/hirari-gui.vst3/Contents/$ARCH-linux"
  g++ -shared -fPIC -std=c++17 -DRELEASE=1 -I"$SDK" -I"$OUT/inc" -I"$SRC" \
    "$SRC/gui_factory.cpp" "$SRC/gui_controller.cpp" "$SRC/gui_view.cpp" "$SRC/sine_processor.cpp" \
    $CORE_TUS -lX11 \
    -o "$OUT/hirari-gui.vst3/Contents/$ARCH-linux/hirari-gui.so"
fi

echo "fixtures built in $OUT:"
echo "  $OUT/adelay.vst3      (effect: load/render/state)"
echo "  $OUT/hirarisine.vst3  (instrument: midi note-on)"
