#!/bin/bash
# Leaves the parts out of the image that the bridge does not need. Many of them have no licence that
# permits a copy (ADR-QVN7), and the SDK adds old programs and libraries that hide the ones of Buildroot.
# The SDK runs this script in each build, after it collects the files of /oem and before it puts them in
# the root file system. After this script, the SDK copies /oem and the overlay.
#
# - /oem keeps only the files of oem-files.txt.
# - The root file system becomes the one of Buildroot, with only the files of sdk-files.txt from the SDK.
# The two lists are next to this script.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
root=$RK_PROJECT_PACKAGE_ROOTFS_DIR
buildroot=$SDK_ROOT_DIR/sysdrv/source/buildroot/$BUILDROOT_VER/output/images/rootfs.tar

cd "$RK_PROJECT_PACKAGE_OEM_DIR"
find . -mindepth 1 ! -type d | sed 's|^\./||' | grep -vxF -f "$here/skellyvision-oem-files.txt" |
	while IFS= read -r file; do rm -f "$file"; done
find . -mindepth 1 -type d -empty -delete

[ -s "$buildroot" ] || { echo "no $buildroot" >&2; exit 1; }
tar -cf "$root.sdk.tar" -C "$root" -T "$here/skellyvision-sdk-files.txt"
rm -rf "$root"
mkdir -p "$root"
tar -xf "$buildroot" -C "$root"
tar -xf "$root.sdk.tar" -C "$root"
rm -f "$root.sdk.tar"
# The mount points of the SDK.
mkdir -p "$root/oem" "$root/userdata"

# The test scripts and pictures that the SDK puts in the data partition.
rm -rf "$RK_PROJECT_PATH_MEDIA/install_to_userdata" "$RK_PROJECT_PACKAGE_USERDATA_DIR"
