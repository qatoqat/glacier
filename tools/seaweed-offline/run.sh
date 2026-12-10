#!/bin/sh
# Runs glacier (the seaweed build) offline: its own GLACIER_HOME with one server, the fake media
# and game server of fake_cp.py (127.0.0.1:39080, 39001, 39002), a control socket, and HTTP(S)
# to anything but 127.0.0.1 sent to a dead proxy. Drive it with ctl.py:
#
#   tools/seaweed-offline/run.sh /path/to/vanilla-media/media &
#   python3 -I tools/seaweed-offline/ctl.py /tmp/glacier-offline/ctl.sock 'click 300 167' 'wait 20000' 'shot /tmp/x.png'
#
# Stop it with: kill $(cat /tmp/glacier-offline/glacier.pid) $(cat /tmp/glacier-offline/fake.pid)
set -eu
media=${1:?usage: run.sh MEDIA_DIR (vanilla-media/media)}
here=$(cd "$(dirname "$0")" && pwd)
bin=${GLACIER_BIN:-$here/../../target/debug/glacier}
run=/tmp/glacier-offline
mkdir -p "$run/home/config"
cat > "$run/home/config/servers.toml" <<EOF
[[server]]
name = "Offline test"
media = "http://127.0.0.1:39080/play/"
page = "http://127.0.0.1:39080/play/"
fonts = ["http://127.0.0.1:39080/play/v2/client/fonts/en/FontLibrary.swf"]
EOF
[ -f "$run/home/config/settings.toml" ] || echo 'check_updates = false' > "$run/home/config/settings.toml"
python3 -I "$here/fake_cp.py" "$media" "$run/fake_cp.log" &
echo $! > "$run/fake.pid"
rm -f "$run/ctl.sock"
dead=http://127.0.0.1:9
http_proxy=$dead https_proxy=$dead HTTP_PROXY=$dead HTTPS_PROXY=$dead NO_PROXY=127.0.0.1,localhost no_proxy=127.0.0.1,localhost \
    GLACIER_HOME="$run/home" GLACIER_CONTROL="$run/ctl.sock" GLACIER_WINDOW=${GLACIER_WINDOW:-950x600} \
    RUST_LOG=${RUST_LOG:-info,glacier=debug} "$bin" > "$run/glacier.log" 2>&1 &
echo $! > "$run/glacier.pid"
wait
