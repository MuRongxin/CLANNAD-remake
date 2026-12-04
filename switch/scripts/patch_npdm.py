#!/usr/bin/env python3
"""Reads or rewrites the program ID of a main.npdm (META/ACID/ACI0, https://switchbrew.org/wiki/NPDM).

  patch_npdm.py --print-tid FILE [--require-signed]
                                                 the ACI0 program ID (stdout), ACID range and
                                                 signature state (stderr); --require-signed fails
                                                 when the ACID signature is all zero
  patch_npdm.py --tid 05004C414E4A0000 IN OUT    ACI0 program ID := TID, ACID range := [TID, TID]

The loader requires ACID.program_id_min <= ACI0.program_id <= ACID.program_id_max, so a new title
ID has to move both. hacBrewPack's --titleid only rewrites ACI0, which is enough for our npdm
(its ACID range is 0x0100000000000000-0x01ffffffffffffff) but not for IDs outside that range.
Rewriting the ACID does not matter for its signature: a self-made npdm's ACID is never signed by
Nintendo, which is why Atmosphere's loader must be patched (sigpatches / sys-patch "ldr").
"""
import argparse
import struct
import sys


def layout(data: bytes):
    if data[0:4] != b"META":
        sys.exit("error: not an npdm (no META magic)")
    aci0_off, aci0_size, acid_off, acid_size = struct.unpack_from("<IIII", data, 0x70)
    if data[aci0_off:aci0_off + 4] != b"ACI0" or data[acid_off + 0x200:acid_off + 0x204] != b"ACID":
        sys.exit("error: npdm has no ACI0/ACID")
    return aci0_off, acid_off


def describe(data: bytes) -> str:
    aci0, acid = layout(data)
    (tid,) = struct.unpack_from("<Q", data, aci0 + 0x10)
    lo, hi = struct.unpack_from("<QQ", data, acid + 0x210)
    (flags,) = struct.unpack_from("<I", data, acid + 0x20C)
    sig = data[acid:acid + 0x100]
    name = data[0x20:0x30].split(b"\0")[0].decode("ascii", "replace")
    return (f"name={name} tid={tid:016X} acid_range={lo:016X}-{hi:016X} "
            f"acid_flags=0x{flags:X} acid_signature={'zero (unsigned)' if not any(sig) else 'present'}")


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--print-tid", metavar="FILE")
    p.add_argument("--require-signed", action="store_true")
    p.add_argument("--tid")
    p.add_argument("files", nargs="*")
    a = p.parse_args()
    if a.print_tid:
        data = open(a.print_tid, "rb").read()
        aci0, _ = layout(data)
        (tid,) = struct.unpack_from("<Q", data, aci0 + 0x10)
        print(describe(data), file=sys.stderr)
        _, acid = layout(data)
        if a.require_signed and not any(data[acid:acid + 0x100]):
            sys.exit("error: this npdm's ACID has no signature (self-made); use main.npdm from a "
                     "retail game's program NCA")
        print(f"{tid:016X}")
        return
    if not a.tid or len(a.files) != 2:
        p.error("usage: patch_npdm.py --tid HEX IN OUT")
    tid = int(a.tid, 16)
    data = bytearray(open(a.files[0], "rb").read())
    aci0, acid = layout(data)
    struct.pack_into("<Q", data, aci0 + 0x10, tid)
    struct.pack_into("<QQ", data, acid + 0x210, tid, tid)
    with open(a.files[1], "wb") as f:
        f.write(data)
    print(f"{a.files[1]}: {describe(bytes(data))}")


if __name__ == "__main__":
    main()
