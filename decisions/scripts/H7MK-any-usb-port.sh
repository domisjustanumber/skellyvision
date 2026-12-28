#!/bin/sh
# Shows which channel a USB camera gets on the board: at the first start, after a restart, after a move to
# another port, and when it is connected while the bridge runs.
# Run it on the board, as root, in /tmp/any with the program `gb` and a config `any.toml` that has CSI
# cameras on channels 0 and 1 and `usb = "any"` on channels 2 and 3. Stop the bridge service first.
# One USB camera is on the port P. No cable moves: `authorized` takes the camera away, and a change of
# the port in the file stands for a move.
export LD_LIBRARY_PATH=/oem/usr/lib; cd /tmp/any; M=any.usb-cameras.json; P=/sys/bus/usb/devices/1-1.2
start(){ /tmp/any/gb run -c any.toml >$1.log 2>&1 </dev/null & B=$!; }
show(){ echo "== $1"; grep -E "channel [23]: [^s]|running with|appeared|is gone|is back|USB cameras changed" $1.log | sed 's/^\[[^T]*T\([^Z]*\)Z [A-Z]* *[^ ]*\]/\1/' | cut -c1-170; }
rm -f $M; start fresh; sleep 5; kill $B; wait $B; show fresh; cat $M; echo
sed 's/"2"/"3"/' $M > m; cp m $M; start remembered; sleep 4; kill $B; wait $B; show remembered
sed 's/1-1.2/4-1/' m > $M; start moved; sleep 4; kill $B; wait $B; show moved; grep place $M
rm $M; echo 0 >$P/authorized; sleep 1; start plugged; sleep 4; echo 1 >$P/authorized; sleep 8; echo 0 >$P/authorized; sleep 3; echo 1 >$P/authorized; sleep 6; show plugged; kill $B; wait $B
cp m $M; start last; sleep 4; show last
