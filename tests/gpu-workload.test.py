import ctypes
import importlib.util
from pathlib import Path
import unittest
from unittest.mock import patch

source = Path(__file__).resolve().parents[1] / "crates/allterm-core/src/gpu_workload.py"
spec = importlib.util.spec_from_file_location("gpu_workload", source)
workload = importlib.util.module_from_spec(spec)
spec.loader.exec_module(workload)


class Driver:
    def __init__(self, free=1024 * 1024 * 1024):
        self.calls = []
        self.free = free

    def __getattr__(self, name):
        def invoke(*args):
            self.calls.append((name, args))
            if name == "cuMemGetInfo_v2":
                args[0]._obj.value = self.free
                args[1]._obj.value = self.free
            elif name in ("cuCtxCreate_v2", "cuMemAlloc_v2", "cuModuleLoadData", "cuModuleGetFunction"):
                args[0]._obj.value = 1
            return 0
        return invoke


class WorkloadTests(unittest.TestCase):
    def execute(self, driver, mode):
        with patch.object(ctypes, "CDLL", return_value=driver), \
             patch.object(workload.subprocess, "check_output", return_value="00000000:65:00.0\n") as query, \
             patch.object(workload.time, "monotonic", side_effect=[0, 0, 0, 2]), \
             patch.object(workload.time, "sleep"):
            workload.run(mode, 64, 1, 3)
        self.assertIn("--id=3", query.call_args.args[0])
        self.assertTrue(any(name == "cuDeviceGetByPCIBusId" and args[1] == b"0000:65:00.0" for name, args in driver.calls))

    def test_memory_uses_driver_and_releases_allocation(self):
        driver = Driver()
        self.execute(driver, "memory")
        names = [name for name, _ in driver.calls]
        self.assertIn("cuMemFree_v2", names)
        self.assertIn("cuCtxDestroy_v2", names)
        size = next(args[1].value for name, args in driver.calls if name == "cuMemAlloc_v2")
        self.assertEqual(size, 64 * 1024 * 1024)

    def test_compute_launches_kernel_and_releases_module(self):
        driver = Driver()
        self.execute(driver, "compute")
        names = [name for name, _ in driver.calls]
        self.assertIn("cuLaunchKernel", names)
        self.assertIn("cuModuleUnload", names)

    def test_insufficient_memory_cleans_up_context(self):
        driver = Driver(free=1)
        with self.assertRaisesRegex(RuntimeError, "空闲显存不足"):
            self.execute(driver, "memory")
        names = [name for name, _ in driver.calls]
        self.assertNotIn("cuMemAlloc_v2", names)
        self.assertIn("cuCtxDestroy_v2", names)

    def test_missing_driver_reports_actionable_error(self):
        with patch.object(ctypes, "CDLL", side_effect=OSError()):
            with self.assertRaisesRegex(RuntimeError, "NVIDIA CUDA 驱动"):
                workload.run("memory", 64, 1, 0)


if __name__ == "__main__":
    unittest.main()
