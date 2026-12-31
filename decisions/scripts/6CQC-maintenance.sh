# bash SCRIPT ADDRESS SECONDS NAME : streams with A2N9-stream-night.py and records the load of this Windows computer each second.
# After 19 s it asks for administrator rights and starts the disk snapshot, then the maintenance.
# It needs PYTHON (a Python with viva_genicam and psutil) and BOARD_KEY (the SSH key file of the board).
here="$(cd "$(dirname "$0")" && pwd)"
typeperf "\\Processor Information(_Total)\\% Processor Time" "\\Processor Information(*)\\% DPC Time" "\\UDPv4\\Datagrams Received Errors" "\\Network Interface(*)\\Packets Received Discarded" "\\PhysicalDisk(_Total)\\% Disk Time" -si 1 -sc $(($2 + 5)) -f CSV -o "$3.perf.csv" -y > /dev/null 2>&1 &
"$PYTHON" -u "$here/A2N9-stream-night.py" "$1" "$2" "$3" &
sleep 19
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$(cygpath -w "$here/6CQC-start.ps1")"
wait
