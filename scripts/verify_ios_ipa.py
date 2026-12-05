#!/usr/bin/env python3
"""Validate the unsigned SentFinder device archive without extracting its contents."""

import json
import plistlib
import struct
import sys
import zipfile
from pathlib import Path

APP = "Payload/SentFinder.app/"


def inspect_ipa(source):
    with zipfile.ZipFile(source) as ipa:
        bad = ipa.testzip()
        if bad:
            raise ValueError(f"bad archive member: {bad}")
        names = ipa.namelist()
        if len(names) != len(set(names)):
            raise ValueError("duplicate archive members")
        if any(not (name == "Payload/" or name.startswith(APP)) or
               ".." in name.split("/") or "\\" in name for name in names):
            raise ValueError("unexpected member outside Payload/SentFinder.app")
        if any({"_CodeSignature", "embedded.mobileprovision"} & set(name.split("/"))
               for name in names):
            raise ValueError("unexpected signing resources in unsigned IPA")
        info = plistlib.loads(ipa.read(APP + "Info.plist"))
        if info.get("CFBundleIdentifier") != "dev.sentfinder.app":
            raise ValueError("unexpected bundle identifier")
        if "_sentfinder._udp" not in info.get("NSBonjourServices", []):
            raise ValueError("missing SentFinder Bonjour service declaration")
        for key in ("CFBundleShortVersionString", "MinimumOSVersion",
                    "NSCameraUsageDescription", "NSLocalNetworkUsageDescription"):
            if not isinstance(info.get(key), str) or not info[key].strip():
                raise ValueError(f"missing {key}")
        executable = info.get("CFBundleExecutable", "")
        if not executable or "/" in executable or "\\" in executable:
            raise ValueError("invalid CFBundleExecutable")
        with ipa.open(APP + executable) as binary:
            header = binary.read(32)
            if len(header) != 32:
                raise ValueError("truncated Mach-O header")
            magic, cpu, _, filetype, count, length, _, _ = struct.unpack("<8I", header)
            if (magic, cpu, filetype) != (0xFEEDFACF, 0x0100000C, 2):
                raise ValueError("expected thin ARM64 Mach-O executable")
            if length > 1024 * 1024:
                raise ValueError("unexpected Mach-O load command size")
            commands = binary.read(length)
            offset, platforms = 0, []
            for _ in range(count):
                if offset + 8 > len(commands):
                    raise ValueError("truncated Mach-O load commands")
                cmd, size = struct.unpack_from("<2I", commands, offset)
                if size < 8 or offset + size > len(commands):
                    raise ValueError("invalid Mach-O load command")
                if cmd == 0x32 and size >= 24:  # LC_BUILD_VERSION
                    platforms.append(struct.unpack_from("<I", commands, offset + 8)[0])
                elif cmd == 0x25 and size >= 16:  # legacy LC_VERSION_MIN_IPHONEOS
                    platforms.append(2)
                offset += size
            if offset != length or platforms != [2]:
                raise ValueError("expected iPhoneOS Mach-O, not macOS or simulator")
        return {**{key: info[key] for key in (
            "CFBundleIdentifier", "CFBundleExecutable", "CFBundleShortVersionString",
            "MinimumOSVersion", "NSLocalNetworkUsageDescription", "NSBonjourServices",
            "NSCameraUsageDescription")}, "platform": "iPhoneOS", "architecture": "arm64",
            "archive_entries": len(names)}


if __name__ == "__main__":
    print(json.dumps(inspect_ipa(Path(sys.argv[1])), indent=2))
