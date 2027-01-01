"""Stream three cameras of an Aura with a shared throughput limit, and measure the rate on the wire and the losses.

    python SCRIPT ADDRESS SECONDS LIMIT...        (BOARD_KEY is the SSH key file, LIMIT is in Mbit/s)
"""
import json,os,subprocess,sys,threading,time
import viva_genicam as vg
A=sys.argv[1]; secs=float(sys.argv[2]); SSH=["ssh","-i",os.environ["BOARD_KEY"],"-o","BatchMode=yes","root@"+A,"python3","-"]
BOARD=r'''
import time
p="/sys/class/net/eth0/statistics/tx_bytes"; e=time.time()+%s; a=[]
while time.time()<e:
    a.append((time.monotonic(),int(open(p).read()))); time.sleep(0.01)
def top(w):
    j=0; m=0
    for i,(t,b) in enumerate(a):
        while t-a[j][0]>w: j+=1
        if t-a[j][0]>w*0.8: m=max(m,(b-a[j][1])*8e-6/(t-a[j][0]))
    return round(m)
print(round((a[-1][1]-a[0][1])*8e-6/(a[-1][0]-a[0][0])),top(0.1),top(1.0))
'''
C=("BridgeFramesCaptured","BridgeFramesSent","BridgeFramesDropped")
def read(s,n,stop):
    last=None
    while not stop.is_set():
        try: f=s.next_frame(timeout_ms=1000)
        except vg.TransportError as e: n["err"]=str(e)[:60]; continue
        if last is not None and f.block_id>last+1: n["lost"]+=f.block_id-last-1
        last=f.block_id; n["n"]+=1; n["b"]+=len(f.payload())
with vg.connect_gige(vg.discover_ip(A,timeout_ms=2000)) as cam:
    old=cam.get("DeviceLinkThroughputLimit"); print("limit now",old)
    try:
        for lim in map(int,sys.argv[3:]):
            cam.set("DeviceLinkThroughputLimit",str(lim*1000000)); st={}; stop=threading.Event(); N={}
            for c in range(3):
                cam.set_enum("SourceSelector",f"Source{c}"); st[c]=cam.stream(auto_packet_size=True,channel=c); st[c].__enter__(); N[c]=dict(n=0,b=0,lost=0,err="")
            T=[threading.Thread(target=read,args=(st[c],N[c],stop)) for c in st]; [t.start() for t in T]; time.sleep(3)
            def cnt():
                r={}
                for c in range(3): cam.set_enum("SourceSelector",f"Source{c}"); r[c]=[cam.get_integer(k) for k in C]
                return r
            for c in N: N[c].update(n=0,b=0,lost=0)
            a=cnt(); t=time.time(); w=subprocess.run(SSH,input=BOARD%secs,capture_output=True,text=True).stdout.split(); d=time.time()-t; b=cnt()
            stop.set(); [x.join() for x in T]
            for c in st: cam.set_enum("SourceSelector",f"Source{c}"); st[c].__exit__(None,None,None)
            print(f"limit {lim}: wire mean {w[0]} top100ms {w[1]} top1s {w[2]} Mbit/s |"," | ".join(f"ch{c} {N[c]['b']*8e-6/d:.0f} Mbit/s {N[c]['n']/d:.0f} fps lost {N[c]['lost']} drop {b[c][2]-a[c][2]} {N[c]['err']}" for c in N),flush=True)
    finally: cam.set("DeviceLinkThroughputLimit",old); print("limit back",cam.get("DeviceLinkThroughputLimit"))
