import socket
from interface import *
from elstertable import *

def log(msg):
    print(msg)


TYPE_DICT = {
    1: "[Request]", 
    2: "[Answer]", 
    9: "[Change]"
}

def parse(frame):
    if len(frame.data) < 5:
        log("Error: Can data < 5 bytes")
        return

    data = frame.data
    datagram_type = data[0] & 0x0f
    can_id = (data[0] & 0xf0) * 8 + data[1]

    if data[2] == 0xFA:
        # Extended index format
        index = (data[3] << 8) + data[4]
        raw_val = (data[5] << 8) + data[6]
    else:
        # Standard index format
        index = data[2]
        raw_val = (data[3] << 8) + data[4]

    entry = lookup_elster_index(index)

    name = entry["Name"]
    typ = entry["Type"]
    english_name = entry.get("EnglishName", name)
    value = interpret_elster_value(raw_val, typ)
    
    type_str = TYPE_DICT.get(datagram_type, "Unknown")

    print(hex(can_id), name, value, datagram_type)


with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
    s.connect(("192.168.178.170", 1234))

    # Show all received frames
    while True:
        data = s.recv(1024)
        frame = from_received_frame(data)
        parse(frame)