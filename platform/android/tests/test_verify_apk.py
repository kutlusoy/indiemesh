import io
import struct
import unittest
import zipfile
from verify_apk import LIBRARIES, verify_apk, verify_elf


def elf(machine, alignment=16384):
    data = bytearray(120)
    data[:6] = b"\x7fELF\x02\x01"
    struct.pack_into("<HH", data, 16, 3, machine)
    struct.pack_into("<Q", data, 32, 64)
    struct.pack_into("<HH", data, 54, 56, 1)
    struct.pack_into("<IIQQQQQQ", data, 64, 1, 5, 0, 0, 0, 120, 120, alignment)
    return bytes(data)


class VerifyApkTest(unittest.TestCase):
    def apk(self, challenge=False, missing=False):
        result = io.BytesIO()
        with zipfile.ZipFile(result, "w") as archive:
            for name, machine in LIBRARIES.items():
                if missing and machine == 62:
                    continue
                archive.writestr(name, elf(machine))
            if challenge:
                archive.writestr("assets/adi-registration.properties", "test")
        result.seek(0)
        return result

    def test_alignment(self):
        verify_elf(elf(183), 183)
        with self.assertRaises(ValueError):
            verify_elf(elf(183, 4096), 183)
        with self.assertRaises(ValueError):
            verify_elf(elf(62), 183)

    def test_apk(self):
        verify_apk(self.apk())
        with self.assertRaises(ValueError):
            verify_apk(self.apk(challenge=True))
        with self.assertRaises(ValueError):
            verify_apk(self.apk(missing=True))


if __name__ == "__main__":
    unittest.main()
