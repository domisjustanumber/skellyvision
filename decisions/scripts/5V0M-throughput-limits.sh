# ADR-5V0M: streams both CSI cameras of an Aura at several throughput limits and prints the frames that
# the bridge dropped. It runs on the Aura, and the receiver too. Copy it with the program to test, as
# /tmp/gb-new. LIMS: the limits in Mbit/s. PSS: the packet sizes. BINS: the programs. SECS: each run.
cd /tmp; chmod +x gb-new; /etc/init.d/S60gige-bridge stop >/dev/null 2>&1; sleep 1
IP=$(ip -4 -o addr show eth0 | awk '{print $4}' | cut -d/ -f1)
for lim in ${LIMS:-40 80 160 900}; do
 { echo "throughput_limit_mbps = $lim"; sed '/^channel = 2/,$d' /userdata/bridge.toml | sed '$d'; } > live.toml
 for b in ${BINS:-/usr/bin/gige-bridge /tmp/gb-new}; do for ps in ${PSS:-9000}; do
  $b run -c live.toml > live-run.log 2>&1 & P=$!; sleep 2
  /tmp/gb-new rx --device $IP --seconds ${SECS:-10} --packet-sizes $ps > live-rx.log 2>&1
  kill $P; wait $P 2>/dev/null
  echo "== limit $lim packet $ps $b"; python3 - <<'P'
import json,re
last={}
for l in open('/tmp/live-run.log'):
    m=re.search(r'\{"stats".*\}',l)
    if m:
        d=json.loads(m.group(0)); last[d['stats']]=d['values']
s=[json.loads(l) for l in open('/tmp/live-rx.log') if l.startswith('{"streams"')]
for i,v in sorted(last.items()): print('  bridge',i,'captured',v['frames_captured'],'dropped',v['frames_dropped'],'max latency ms',round(v['latency_max_us']/1e3,1))
for v in (s[0]['streams'] if s else []): print('  rx',v['stream'],'frames',v['frames'],'missing',v['missing_blocks'],'incomplete',v['incomplete'],'p50',v['jpeg_bytes_p50'],'max',v['jpeg_bytes_max'],'mbit',round(v['mbit_s'],1))
P
 done; done
done
/etc/init.d/S60gige-bridge start >/dev/null 2>&1; sleep 2; pidof gige-bridge
