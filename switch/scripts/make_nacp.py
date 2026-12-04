#!/usr/bin/env python3
"""Writes the NSP's control.nacp (0x4000 bytes) for CLANNAD Remake.

Field offsets follow switchbrew's NACP layout (https://switchbrew.org/wiki/NACP):
  0x0000  16 title entries of 0x300 (name 0x200, publisher 0x100), indexed by language:
          0 AmericanEnglish, 1 BritishEnglish, 2 Japanese, ..., 13 TraditionalChinese,
          14 SimplifiedChinese, 15 BrazilianPortuguese
  0x3025  startup_user_account (1 = Required: the system asks for a user at launch)
  0x302C  supported_language_flag (bit per language index)
  0x3034  screenshot (0 = allowed), 0x3035 video_capture (2 = enabled)
  0x3038  presence_group_id
  0x3040  rating_age[0x20] (0xFF = no rating)
  0x3060  display_version[0x10]
  0x3070  add_on_content_base_id
  0x3078  save_data_owner_id
  0x3080  user_account_save_data_size, 0x3088 user_account_save_data_journal_size
  0x30B0  local_communication_id[8]
  0x30F0  logo_type, 0x30F8 seed_for_pseudo_device_id
  0x3148  user_account_save_data_size_max, 0x3150 user_account_save_data_journal_size_max

Usage: make_nacp.py --title-id 01004C414E4E0000 --version 2.0.0 --out control.nacp
       [--minimal] [--title-suffix " Diag A"]
--minimal (NSP launch diagnostics): no account save data, no user selection at launch
(startup_user_account = None), no video capture; everything else as normal. The game then keeps
its saves on the SD card, as the .nro does.
"""
import argparse
import struct

LANGUAGES = [
    "AmericanEnglish", "BritishEnglish", "Japanese", "French", "German",
    "LatinAmericanSpanish", "Spanish", "Italian", "Dutch", "CanadianFrench",
    "Portuguese", "Russian", "Korean", "TraditionalChinese", "SimplifiedChinese",
    "BrazilianPortuguese",
]
TITLES = {
    0: "CLANNAD Remake",
    1: "CLANNAD Remake",
    2: "CLANNAD リメイク",
    13: "CLANNAD 重製版",
    14: "CLANNAD 重制版",
}
PUBLISHER = "MuRongxin (Switch port: niceboat0)"
MIB = 1 << 20
# A full save (story snapshot with both days of rollback) is capped at 16 MiB by
# persistence::MAX_SAVE_BYTES; slots, settings and records add little. Start at 64 MiB with a
# 32 MiB journal (every write is committed on its own) and allow growth to 1 GiB.
SAVE_SIZE = 64 * MIB
SAVE_JOURNAL = 32 * MIB
SAVE_SIZE_MAX = 1024 * MIB
SAVE_JOURNAL_MAX = 64 * MIB


def build(title_id: int, version: str, minimal: bool = False, suffix: str = "",
          video_capture: int = 0, user_select: bool = True, account_save: bool = True) -> bytes:
    nacp = bytearray(0x4000)

    def put(offset, fmt, *values):
        struct.pack_into(fmt, nacp, offset, *values)

    for index in range(16):
        name = (TITLES.get(index, TITLES[0]) + suffix).encode("utf-8")
        publisher = PUBLISHER.encode("utf-8")
        assert len(name) < 0x200 and len(publisher) < 0x100
        base = index * 0x300
        nacp[base:base + len(name)] = name
        nacp[base + 0x200:base + 0x200 + len(publisher)] = publisher
    if not minimal and user_select:
        put(0x3025, "<B", 1)                 # startup_user_account: Required
    put(0x302C, "<I", (1 << 16) - 1)         # every language slot has a title and icon
    put(0x3034, "<B", 0)                     # screenshots allowed
    # video_capture: 0 Disable (default, like nacptool/homebrew), 1 Manual, 2 Enable. With 2 AM
    # boosts system memory through NS and allocates the recording buffer itself; confirmed on
    # hardware (FW 21.2.0, AMS 1.12.1): user select + video capture 2 crashes am 2128-0007,
    # user select alone or with save data starts fine. Keep 0.
    if not minimal:
        put(0x3035, "<B", video_capture)
    put(0x3038, "<Q", title_id)              # presence_group_id
    nacp[0x3040:0x3060] = b"\xff" * 0x20     # no age ratings
    display = version.encode("ascii")[:0xF]
    nacp[0x3060:0x3060 + len(display)] = display
    put(0x3070, "<Q", title_id + 0x1000)     # add_on_content_base_id
    put(0x3078, "<Q", title_id)              # save_data_owner_id
    if not minimal and account_save:
        put(0x3080, "<q", SAVE_SIZE)
        put(0x3088, "<q", SAVE_JOURNAL)
    for i in range(8):
        put(0x30B0 + 8 * i, "<Q", title_id)  # local_communication_id
    put(0x30F0, "<B", 2)                     # logo_type: Nintendo
    put(0x30F8, "<Q", title_id)              # seed_for_pseudo_device_id
    if not minimal and account_save:
        put(0x3148, "<q", SAVE_SIZE_MAX)
        put(0x3150, "<q", SAVE_JOURNAL_MAX)
    return bytes(nacp)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--title-id", required=True, help="hex, e.g. 01004C414E4E0000")
    parser.add_argument("--version", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--minimal", action="store_true", help="no save data / user selection")
    parser.add_argument("--title-suffix", default="", help="appended to every title name")
    parser.add_argument("--video-capture", type=int, choices=(0, 1, 2), default=0,
                        help="0 Disable (default), 1 Manual, 2 Enable")
    parser.add_argument("--no-user-select", action="store_true", help="startup_user_account None")
    parser.add_argument("--no-account-save", action="store_true", help="no account save data sizes")
    args = parser.parse_args()
    title_id = int(args.title_id, 16)
    # An application ID keeps its low 12 bits clear (the patch ID is +0x800); our own IDs end in
    # 0000 (add-ons at +0x1000). The first byte may be 01-ff: renpy2nsp-style homebrew NSPs use
    # 10-ff (outside the official 01xx range) and launch fine under Atmosphere.
    assert title_id >> 56 >= 0x01 and title_id & 0xFFF == 0, "title ID xx...000, first byte 01-ff"
    data = build(title_id, args.version, args.minimal, args.title_suffix, args.video_capture,
                 not args.no_user_select, not args.no_account_save)
    with open(args.out, "wb") as f:
        f.write(data)
    print(f"{args.out}: {len(data)} bytes, title {title_id:016X}, version {args.version}"
          f"{', minimal (no save data, no user selection)' if args.minimal else ''}")


if __name__ == "__main__":
    main()
