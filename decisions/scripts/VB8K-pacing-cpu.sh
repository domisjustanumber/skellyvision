#!/bin/sh
# Compare the CPU use of the bridge on a LuckFox Aura with fq and with userspace pacing.
#
# Usage: sh <this file> <adb program> <gige-bridge program> <device address> <output folder> <qdisc>...
# For example, the qdisc list "fq pfifo_fast". With pfifo_fast, the bridge paces in userspace.
#
# For each qdisc, the bridge starts again, a receiver on this computer runs for 20 s, and the board
# counts the CPU ticks of the bridge for 12 s of that time. At the end, the board gets its usual fq back.
ADB=$1 RX=$2 DEVICE=$3 OUT=$4
shift 4
restart='setsid /etc/init.d/S60gige-bridge restart >/dev/null 2>&1 </dev/null; sleep 4'
for q in "$@"; do
	"$ADB" shell "/etc/init.d/S60gige-bridge stop >/dev/null; tc qdisc replace dev eth0 root $q; $restart"
	"$RX" rx --device "$DEVICE" --seconds 20 >"$OUT/$q.jsonl" 2>/dev/null &
	sleep 5
	echo "$q"
	"$ADB" shell 'P=$(pidof gige-bridge); a=$(cut -d" " -f14,15 /proc/$P/stat); sleep 12
		echo "$a $(cut -d" " -f14,15 /proc/$P/stat)" |
		awk "{u=(\$3-\$1)/12; s=(\$4-\$2)/12; print \"  CPU % of one core: user\", u, \"system\", s, \"sum\", u+s}"
		grep "stream socket" /var/log/messages | tail -1 | grep -o "pacing.*"'
	wait
done
"$ADB" shell "/etc/init.d/S45fq-pacing start; $restart"
