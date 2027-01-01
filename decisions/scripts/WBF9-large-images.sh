#!/bin/bash
# Streams two CSI cameras and two folders of large JPEG images from an Aura, and counts the losses.
#
#   bash WBF9-large-images.sh ADDRESS SECONDS OUT_PREFIX        (BOARD_KEY is the SSH key file)
#
# The pictures are made with ffmpeg, so they show no camera image. The config of the Aura comes back at the end, also
# after a failure. Channels 0 and 1 of that config must be the CSI cameras, and "# Two USB cameras" must start the rest.
here="$(cd "$(dirname "$0")" && pwd)"
W="viva-genicam @ https://github.com/domisjustanumber/viva-genicam/releases/download/wheels-v0.13.1-jpeg.3/viva_genicam-0.13.1-cp310-abi3-win_amd64.whl"
board() { ssh -i "$BOARD_KEY" -o BatchMode=yes "root@$address" "$1"; }
address="$1"; work="$(mktemp -d)"
make_images() { # FOLDER START_SCALE QUALITY
	mkdir "$work/$1"
	ffmpeg -v error -f lavfi -i "mandelbrot=size=1280x720:rate=30:start_scale=$2" -frames:v 60 \
		-vf "noise=alls=14:allf=t,format=yuvj422p" -q:v "$3" "$work/$1/%03d.jpg"
}
make_images a 3 7
make_images b 0.05 10
trap 'board "/etc/init.d/S60gige-bridge stop; [ -f /userdata/bridge.toml.normal ] && mv /userdata/bridge.toml.normal /userdata/bridge.toml; rm -rf /userdata/big; /etc/init.d/S60gige-bridge start"; rm -rf "$work"' EXIT
tar c -C "$work" a b | board 'rm -rf /userdata/big; mkdir /userdata/big && tar x -C /userdata/big && chmod -R a+rX /userdata/big'
{
	board 'sed "/^# Two USB cameras/,\$d" /userdata/bridge.toml'
	for c in 2:a 3:b; do
		printf '[[camera]]\nchannel = %s\nreplay = "/userdata/big/%s"\nreplay_rates = [120.0]\nwidth = 1280\nheight = 720\nfps = 120\n\n' "${c%:*}" "${c#*:}"
	done
} > "$work/big.toml"
board 'cat > /tmp/big.toml' < "$work/big.toml"
board '/etc/init.d/S60gige-bridge stop; cp -p /userdata/bridge.toml /userdata/bridge.toml.normal && cat /tmp/big.toml > /userdata/bridge.toml; /etc/init.d/S60gige-bridge start; sleep 6'
PYTHONUTF8=1 uv run -q --no-project --with "$W" --with psutil python "$here/WBF9-four-streams.py" "$address" "$2" "$3"
board 'for i in 0 1 2 3; do grep "stats\":$i" /var/log/messages | tail -1; done; cat /sys/class/thermal/thermal_zone0/temp; ethtool -S eth0 | grep -i pause'
