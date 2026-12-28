#!/bin/bash
# Leaves the parts out of the image that the bridge does not need. Many of them have no licence that
# permits a copy (ADR-QVN7). The SDK runs this script in each build, after it collects the files of
# /oem and before it puts them in the root file system.
#
# /oem keeps only the files of oem-files.txt, which is next to this script.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
root=$RK_PROJECT_PACKAGE_ROOTFS_DIR

cd "$RK_PROJECT_PACKAGE_OEM_DIR"
find . -mindepth 1 ! -type d | sed 's|^\./||' | grep -vxF -f "$here/skellyvision-oem-files.txt" |
	while IFS= read -r file; do rm -f "$file"; done
find . -mindepth 1 -type d -empty -delete

# The files that an earlier build put in the root file system.
rm -rf "$root/oem"
# The Wi-Fi program of Rockchip, the link to its camera tuning files, and its test scripts.
rm -rf "$root/usr/bin/rkwifi_server" "$root/usr/lib/librkwifibt.so" "$root/etc/iqfiles" \
	"$root/rockchip_test" "$root/etc/init.d/S99_auto_reboot"
# The test scripts and pictures that the SDK puts in the data partition.
rm -rf "$RK_PROJECT_PATH_MEDIA/install_to_userdata" "$RK_PROJECT_PACKAGE_USERDATA_DIR"
