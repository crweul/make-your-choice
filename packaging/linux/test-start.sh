#!/bin/bash
# Starts a Linux package on X11 in a clean Ubuntu 22.04 container without network access, and
# fails unless the window shows, stays open and has something drawn in it. It catches a library the
# package neither brings nor depends on, which the build machine has and a user's computer may not.
#
# Then it does the same with Ubuntu's software Vulkan driver, which leaves the window black when the
# app draws with it. The driver comes second because it installs libraries the first start must miss.
#
# Usage: test-start.sh <file.AppImage | file.deb> <folder for the screenshots>
set -euo pipefail

file="$(readlink -f "$1")"
mkdir -p "$2"
shots="$(readlink -f "$2")"
name="$(basename "$file")"

# xvfb is the display, xdotool finds the window and imagemagick takes the screenshot.
packages="xvfb xdotool imagemagick"
case "$name" in
    *.AppImage)
        # What an AppImage expects of every desktop.
        packages+=" libfontconfig1 libfreetype6 libx11-6 libx11-xcb1 libxcursor1 libxi6"
        prepare="chmod 755 /test/$name && ! ldconfig -p | grep libxkbcommon-x11"
        start="/test/$name"
        ;;
    *.deb)
        # Its own dependencies have to be enough.
        prepare="apt-get install -y --no-install-recommends /test/$name"
        start="make-your-choice"
        ;;
    *)
        echo "::error::$name is neither an AppImage nor a .deb." >&2
        exit 1
        ;;
esac

context="$(mktemp -d)"
chmod 755 "$context"
trap 'rm -rf "$context"' EXIT
cp "$file" "$context/$name"

cat >"$context/start.sh" <<'EOF'
#!/bin/bash
set -uo pipefail
export DISPLAY=:99 APPIMAGE_EXTRACT_AND_RUN=1

Xvfb "$DISPLAY" -screen 0 1280x900x24 >/tmp/xvfb.log 2>&1 &
for _ in $(seq 50); do
    xdotool getdisplaygeometry >/dev/null 2>&1 && break
    sleep 0.2
done

"$1" >/tmp/app.log 2>&1 &
app=$!

finish() {
    import -window root "/shots/$2.png" || true
    cat /tmp/app.log
    find "$HOME" -name 'make-your-choice*.log' -exec cat {} +
    echo "$3"
    exit "$1"
}

# A window nothing is drawn in has one color.
drawn() {
    local colors
    colors="$(import -window "$1" png:- 2>/dev/null | identify -format %k - 2>/dev/null)"
    [ "${colors:-0}" -gt 1 ]
}

for _ in $(seq 60); do
    kill -0 "$app" 2>/dev/null || finish 1 "$2" "::error::$2 quit instead of showing its window."
    window="$(xdotool search --onlyvisible --name '^Make Your Choice$' 2>/dev/null | head -n 1)"
    if [ -n "$window" ]; then
        sleep 5
        for _ in $(seq 10); do
            kill -0 "$app" 2>/dev/null || finish 1 "$2" "::error::$2 quit right after showing its window."
            drawn "$window" && finish 0 "$2" "$2 starts."
            sleep 1
        done
        finish 1 "$2" "::error::$2 shows its window, but draws nothing in it."
    fi
    sleep 1
done
finish 1 "$2" "::error::$2 showed no window within a minute."
EOF

cat >"$context/Dockerfile" <<EOF
FROM ubuntu:22.04 AS clean
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends $packages
COPY . /test/
RUN $prepare
RUN useradd -m user
USER user

FROM clean AS software-vulkan
USER root
RUN apt-get install -y --no-install-recommends mesa-vulkan-drivers
USER user
EOF

chmod 777 "$shots"
for setup in clean software-vulkan; do
    image="myc-start-test-$setup"
    docker build --quiet --target "$setup" --tag "$image" "$context"
    docker run --rm --network none --volume "$shots:/shots" "$image" \
        bash /test/start.sh "$start" "$name-$setup"
done
