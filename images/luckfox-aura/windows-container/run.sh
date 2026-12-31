#!/bin/sh
# Runs in the container of this folder. /src is the repository on Windows, /out the folder for the
# results, and /mnt/aura the Docker volume with the build.
set -eu
work=/mnt/aura
# A Windows folder has no Linux file modes and can have CRLF line ends. A clone has the files as they
# are in the commit.
git config --global --add safe.directory '*'
rm -rf "$work/repo"
git clone -q /src "$work/repo"
# The keys are in /out/keys, so that they stay when the volume is deleted.
if [ -f /out/keys/key.pem ]; then
	mkdir -p -m 700 "$work/keys"
	rm -f "$work"/keys/*.pem
	cp /out/keys/key.pem /out/keys/cert.pem "$work/keys/"
	if [ -f /out/keys/root.pem ]; then cp /out/keys/root.pem "$work/keys/"; fi
	chmod 600 "$work/keys/key.pem"
fi
cd "$work/repo"
python3 tools/build_aura_image.py --work "$work" "$@"
mkdir -p /out/keys
[ -f /out/keys/key.pem ] || cp "$work"/keys/*.pem /out/keys/
cp -r "$work/out/." /out/
rm -rf "$work/out"
echo "The files are in the folder aura-out, next to the repository."
