#!/bin/bash
# variant <name> <display number> <env...>
mkdir -p out
variant() {
    local n=$1 d=$2; shift 2
    export DISPLAY=:$d HOME=$PWD/home/$n XDG_RUNTIME_DIR=$PWD/run/$n
    mkdir -p "$HOME" "$XDG_RUNTIME_DIR"; chmod 700 "$XDG_RUNTIME_DIR"
    Xvfb ":$d" -screen 0 1280x900x24 >/dev/null 2>&1 & local x=$!
    sleep 2
    env "$@" "$PWD/squashfs-root/AppRun" >"out/$n.log" 2>&1 & local app=$!
    sleep 12
    timeout 5 import -window root "out/$n.png"
    echo "$n: $(identify -format '%k colours' "out/$n.png") | $(grep -c 'Failed to initialize' "out/$n.log") fallbacks | libs: $(grep -oE '/[^ ]*(libvulkan[^ /]*|libEGL[^ /]*|swrast[^ /]*|lvp[^ /]*|libGLX[^ /]*)$' /proc/$app/maps | sort -u | xargs -n1 basename | paste -sd ' ')" >"out/$n.txt"
    find "$HOME" -name 'make-your-choice*.log' -exec cat {} + | grep -viE 'network|DNS ' | cut -c1-300 >"out/$n.app.log"
    kill -9 $app $x 2>/dev/null
}
novk="VK_ICD_FILENAMES=/nonexistent.json VK_DRIVER_FILES=/nonexistent.json"
noegl="__EGL_VENDOR_LIBRARY_FILENAMES=/nonexistent.json"
variant all 101 A=1 &
variant no-vulkan 102 $novk &
variant no-egl 103 $noegl &
variant neither 104 $novk $noegl &
variant wgpu-gl 105 WGPU_BACKEND=gl &
variant wgpu-vulkan 106 WGPU_BACKEND=vulkan &
variant nodri3 107 LIBGL_DRI3_DISABLE=1 MESA_VK_WSI_PRESENT_MODE=immediate &
for _ in $(seq 40); do [ -z "$(jobs -r)" ] && break; sleep 1; done
cat out/*.txt
timeout 10 vulkaninfo --summary 2>/dev/null | grep -E "deviceName|driverInfo|apiVersion"
for n in all no-vulkan; do echo "-- $n"; cat "out/$n.log" "out/$n.app.log" | cut -c1-300 | head -40; done
