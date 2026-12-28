#!/bin/sh
# Restarts or switches off the board, and prints how long it takes to come back and what the power chip
# (RK801) wrote about it. Usage: T4K2-power-chip.sh <board address> <reboot|poweroff|chip>
# "chip" makes the file systems read-only and sets DEV_OFF of the RK801, as the kernel driver can do.
# With "chip" the board can stay off. Then a person must disconnect and connect its supply.
board="root@$1"
case "$2" in
reboot | poweroff) command="sync; (sleep 1; $2) >/dev/null 2>&1 &" ;;
chip) command='sync; (sleep 1; echo u >/proc/sysrq-trigger; sleep 1
	i2cset -y -f 0 0x27 0x17 $(($(i2cget -y -f 0 0x27 0x17) | 1))) >/dev/null 2>&1 &' ;;
*) echo "usage: $0 <board address> <reboot|poweroff|chip>" && exit 1 ;;
esac
start=$(date +%s)
timeout 8 ssh -o BatchMode=yes "$board" "$command"
sleep 5
until ssh -o BatchMode=yes -o ConnectTimeout=2 "$board" true 2>/dev/null; do
	sleep 0.5
	[ $(($(date +%s) - start)) -gt 80 ] && echo "$2: not back after 80 s" && exit
done
echo "$2: back after $(($(date +%s) - start)) s"
ssh -o BatchMode=yes "$board" 'dmesg | grep -o "source: on.*"'
