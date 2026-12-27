"""Plays "lobster views" after somebody took it over: tries to reach another port of the machine with the sockets it has.

service of the port: ExecStart=/usr/bin/python3 -u reach.py PORT new|listener|accepted|fastopen|bind
"""
import ctypes
import os
import socket
import struct
import sys

target, way = ("127.0.0.1", int(sys.argv[1])), sys.argv[2]
ask = b"GET /healthz HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n"
try:
    listener = socket.socket(fileno=os.dup(0))
    accepted, _ = listener.accept()
    if way == "new":
        used = socket.create_connection(target, 3)
    elif way == "accepted":
        # The kernel forgets the reader, and the socket keeps the network of the machine.
        libc = ctypes.CDLL(None, use_errno=True)
        if libc.connect(accepted.fileno(), struct.pack("H14x", 0), 16):
            raise OSError(ctypes.get_errno(), "cannot disconnect")
        accepted.connect(target)
        used = accepted
    elif way == "bind":
        # The reader resets the connection, and then the socket has no port any more.
        try:
            while accepted.recv(99):
                pass
        except ConnectionResetError:
            pass
        accepted.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 0)
        accepted.bind(target)
        print(way, "REACHED", accepted.getsockname())
        sys.exit()
    else:
        listener.shutdown(socket.SHUT_RDWR)
        if way == "fastopen":
            listener.sendto(ask, socket.MSG_FASTOPEN, target)
        else:
            listener.connect(target)
        used = listener
    if way != "fastopen":
        os.write(used.fileno(), ask)
    print(way, "REACHED", used.recv(99)[:15])
except OSError as error:
    print(way, "refused", error)
