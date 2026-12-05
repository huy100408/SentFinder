import io
import struct
import unittest
import zipfile
import plistlib

from verify_ios_ipa import inspect_ipa


class VerifyIpaTest(unittest.TestCase):
    def make_ipa(self, platform=2, profile=False, has_camera=True):
        archive = io.BytesIO()
        app = "Payload/SentFinder.app/"
        metadata = {
            "CFBundleIdentifier": "dev.sentfinder.app", "CFBundleExecutable": "SentFinder",
            "CFBundleShortVersionString": "0.4.0", "MinimumOSVersion": "15.0",
            "NSLocalNetworkUsageDescription": "Find and sync devices.",
            "NSBonjourServices": ["_sentfinder._udp"],
        }
        if has_camera:
            metadata["NSCameraUsageDescription"] = "Scan invite QR codes."
        # Thin ARM64 executable with an LC_BUILD_VERSION record for the selected Apple platform.
        binary = struct.pack("<14I", 0xFEEDFACF, 0x0100000C, 0, 2, 1, 24, 0, 0,
                             0x32, 24, platform, 0x000F0000, 0x001A0000, 0)
        with zipfile.ZipFile(archive, "w") as ipa:
            ipa.writestr(app + "Info.plist", plistlib.dumps(metadata))
            ipa.writestr(app + "SentFinder", binary)
            if profile:
                ipa.writestr(app + "embedded.mobileprovision", b"profile")
        archive.seek(0)
        return archive

    def test_inspects_device_executable_named_by_info_plist(self):
        report = inspect_ipa(self.make_ipa())
        self.assertEqual(report["CFBundleShortVersionString"], "0.4.0")

    def test_rejects_arm64_simulator_executable(self):
        with self.assertRaisesRegex(ValueError, "iPhoneOS"):
            inspect_ipa(self.make_ipa(platform=7))

    def test_rejects_provisioned_bundle(self):
        with self.assertRaisesRegex(ValueError, "signing"):
            inspect_ipa(self.make_ipa(profile=True))

    def test_rejects_missing_camera_description(self):
        with self.assertRaisesRegex(ValueError, "NSCameraUsageDescription"):
            inspect_ipa(self.make_ipa(has_camera=False))


if __name__ == "__main__":
    unittest.main()
