"""Receive channels 0 to 2 of a bridge at the same time for 30 s, and print the complete and lost frames.

    python SCRIPT ADDRESS

It needs the package `viva_genicam` with stream channels.
"""

import sys,threading,time,viva_genicam as vg
d=vg.discover_ip(sys.argv[1],timeout_ms=2000)
with vg.connect_gige(d) as cam:
    ss={}
    for ch in range(3):
        cam.set_enum("SourceSelector",f"Source{ch}"); s=cam.stream(auto_packet_size=True,channel=ch); s.__enter__(); ss[ch]=s
    end=time.monotonic()+30; err={}
    def rd(ch,s):
        try:
            while time.monotonic()<end: s.next_frame(timeout_ms=1000)
        except Exception as e: err[ch]=e
    ts=[threading.Thread(target=rd,args=x) for x in ss.items()]; [t.start() for t in ts]; [t.join() for t in ts]
    for ch,s in ss.items():
        x=s.stats(); print(ch,"complete",x.frames_complete,"lost",x.frames_lost,f"{x.avg_mbps:.0f} Mbit/s",err.get(ch,""))
    for ch,s in ss.items(): cam.set_enum("SourceSelector",f"Source{ch}"); s.__exit__(None,None,None)
