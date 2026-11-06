import copy
import unittest

from check_image_release import validate


class CapabilitySmokeTests(unittest.TestCase):
    def setUp(self):
        self.caps = {
            "version": "0.0.1",
            "png_processing": {"available": True},
            "jpeg_processing": {"available": True},
            "webp_processing": {"available": True, "native_webp_available": True},
            "mcp": {"enabled": True},
        }

    def test_full_image_build(self):
        validate("fileforge 0.0.1\r\n", self.caps, "0.0.1")

    def test_wrong_binary_version(self):
        with self.assertRaises(ValueError):
            validate("fileforge 0.0.2", self.caps, "0.0.1")

    def test_wrong_capability_version(self):
        self.caps["version"] = "0.0.2"
        with self.assertRaises(ValueError):
            validate("fileforge 0.0.1", self.caps, "0.0.1")

    def test_absent_or_false_features(self):
        for feature, field in (("png_processing", "available"),
                               ("jpeg_processing", "available"),
                               ("webp_processing", "available"),
                               ("webp_processing", "native_webp_available"),
                               ("mcp", "enabled")):
            for value in (False, None, "true", 1):
                with self.subTest(feature=feature, field=field, value=value):
                    caps = copy.deepcopy(self.caps)
                    caps[feature][field] = value
                    with self.assertRaises(ValueError):
                        validate("fileforge 0.0.1", caps, "0.0.1")
            caps = copy.deepcopy(self.caps)
            del caps[feature]
            with self.assertRaises(ValueError):
                validate("fileforge 0.0.1", caps, "0.0.1")


if __name__ == "__main__":
    unittest.main()
