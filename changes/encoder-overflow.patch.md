The H.264 stream of a CSI camera goes on after a frame that is too large for the hardware encoder. The bridge drops that frame and logs a warning. Before, each later frame could also be lost.
