#!/bin/bash
# variant <name> <display number> <screen> <when icewm starts: early|late|none> <resize: yes|no> <env/launcher...>
mkdir -p out
shot() { # file, window id
    import -window "$2" "$1.window.png" 2>/dev/null; import -window root "$1.root.png" 2>/dev/null
    echo "$(basename "$1"): window colours $(identify -format '%k %wx%h' "$1.window.png" 2>/dev/null), root colours $(identify -format '%k' "$1.root.png" 2>/dev/null)"
}
variant() {
    local n=$1 d=$2 screen=$3 wm=$4 resize=$5; shift 5
    export DISPLAY=:$d HOME=$PWD/home/$n XDG_RUNTIME_DIR=$PWD/run/$n
    mkdir -p "$HOME" "$XDG_RUNTIME_DIR"; chmod 700 "$XDG_RUNTIME_DIR"
    Xvfb ":$d" -screen 0 "$screen" >/dev/null 2>&1 & local x=$!
    sleep 2
    [ "$wm" = early ] && { icewm >/dev/null 2>&1 & sleep 2; }
    "$@" >"out/$n.log" 2>&1 & local app=$!
    sleep 10
    local w; w=$(xdotool search --onlyvisible --name '^Make Your Choice$' | head -1)
    {
        echo "== $n (window ${w:-none})"
        shot "out/$n.1-before" "$w"
        [ "$wm" = late ] && { icewm >/dev/null 2>&1 & sleep 2; shot "out/$n.2-wm" "$w"; }
        if [ "$resize" = yes ]; then
            xdotool windowmove "$w" 0 0; xdotool windowsize "$w" 796 570; sleep 1
            shot "out/$n.3-resized" "$w"; sleep 5; shot "out/$n.4-later" "$w"
            xdotool mousemove 300 200; sleep 1; xdotool mousemove 320 260; sleep 1; shot "out/$n.5-mouse" "$w"
        fi
        xwininfo -id "$w" | grep -E "Depth|Visual|Map State|Width|Height"
        xwininfo -tree -root | grep '": ("'
    } >"out/$n.txt" 2>&1
    kill $app; kill $x
}
app=$PWD/squashfs-root/AppRun
no_egl="env __EGL_VENDOR_LIBRARY_FILENAMES=/dev/null"
variant baseline 101 800x600x24 late yes "$app" &
variant firejail 102 800x600x24 late yes firejail --quiet --noprofile --net=none "$app" &
variant bigscreen 103 1280x900x24 late yes "$app" &
variant nowm 104 1280x900x24 none no "$app" &
variant earlywm 105 1280x900x24 early yes "$app" &
variant glx 106 800x600x24 late yes $no_egl "$app" &
variant softpipe 107 800x600x24 late yes env GALLIUM_DRIVER=softpipe "$app" &
variant nogl 108 800x600x24 late yes $no_egl __GLX_VENDOR_LIBRARY_NAME=none "$app" &
wait
cat out/*.txt
for f in out/*.log; do echo "-- $f"; tail -5 "$f"; done
