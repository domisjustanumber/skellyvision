# BoardConfig lines added after the LuckFox eMMC Buildroot BoardConfig. A later export wins.
# The tool tools/aura_image.py also adds RK_PARTITION_CMD_IN_ENV and the fragment lists, because
# they start from the LuckFox values.

# The Buildroot version. The SDK has 2025.02.6. tools/build_aura_image.py downloads this one, and it holds
# the SHA-256 of the archive.
export BUILDROOT_VER=buildroot-2026.11

# The root file systems: read-only squashfs in system_a and system_b. U-Boot sets root= to the
# slot that it boots. The data partition is ext4. The start-up checks it, and formats it when it
# cannot be mounted.
export RK_PARTITION_FS_TYPE_CFG=system_a@IGNORE@squashfs,userdata@/userdata@ext4
export RK_SQUASHFS_COMP=xz

# No oem partition: the applications go into the root file system, so one update changes them all.
export RK_BUILD_APP_TO_OEM_PARTITION=n

# RAUC does the updates, not the rk_ota tool of the SDK. The build script of the SDK thinks that
# a value of "n" is on, so these values are empty.
export RK_ENABLE_OTA=
export RK_ENABLE_RECOVERY=

# The script that leaves out the parts of the SDK that the bridge does not need (leave-out.sh).
export RK_PRE_BUILD_OEM_SCRIPT=skellyvision-leave-out.sh
# With a model name here, the SDK links the AI model after that script.
export RK_NPU_MODEL=
export RK_AUDIO_MODEL=
