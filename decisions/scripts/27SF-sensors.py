"""Print the temperature and the analogue inputs of a bridge.

    python SCRIPT ADDRESS

It needs the package `viva_genicam`.
"""

import sys

import viva_genicam as vg

with vg.connect_gige(vg.discover_ip(sys.argv[1], timeout_ms=2000)) as cam:
    print("DeviceTemperature", cam.get("DeviceTemperature"))
    for i in range(8):
        cam.set("BridgeAnalogInputSelector", str(i))
        print(i, cam.get("BridgeAnalogInputVoltage"))
