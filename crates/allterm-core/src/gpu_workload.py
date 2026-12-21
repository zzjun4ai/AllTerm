"""AllTerm CUDA workloads: Python standard library and NVIDIA driver only."""
import ctypes as C
import sys
import subprocess
import time


def run(mode, memory_mib, duration, gpu_index):
    try:
        cuda = C.CDLL("libcuda.so.1")
    except OSError as exc:
        raise RuntimeError("未找到 NVIDIA CUDA 驱动 libcuda.so.1") from exc

    def call(name, *args):
        code = getattr(cuda, name)(*args)
        if code:
            message = C.c_char_p()
            cuda.cuGetErrorString(code, C.byref(message))
            detail = message.value.decode() if message.value else str(code)
            raise RuntimeError(f"{name}: {detail}")

    context, buffer, module = C.c_void_p(), C.c_uint64(), C.c_void_p()
    device = C.c_int()
    call("cuInit", 0)
    bus_id = subprocess.check_output([
        "nvidia-smi", "--id=" + str(gpu_index), "--query-gpu=pci.bus_id", "--format=csv,noheader"
    ], text=True, timeout=10).strip()
    domain, bus, slot = bus_id.split(":")
    bus_id = f"{domain[-4:]}:{bus}:{slot}".encode()
    call("cuDeviceGetByPCIBusId", C.byref(device), bus_id)
    call("cuCtxCreate_v2", C.byref(context), 0, device)
    try:
        free, total = C.c_size_t(), C.c_size_t()
        call("cuMemGetInfo_v2", C.byref(free), C.byref(total))
        size = memory_mib * 1024 * 1024 if mode == "memory" else 4 * 1024 * 1024
        if size > free.value:
            raise RuntimeError(f"空闲显存不足：请求 {size // 1048576} MiB，可用 {free.value // 1048576} MiB")
        call("cuMemAlloc_v2", C.byref(buffer), C.c_size_t(size))
        call("cuMemsetD8_v2", buffer, 0, C.c_size_t(size))
        if mode == "compute":
            ptx = b""".version 6.0
.target sm_52
.address_size 64
.visible .entry burn(.param .u64 out) {
 .reg .pred %p;
 .reg .b32 %r<5>;
 .reg .b64 %a<3>;
 .reg .f32 %f<2>;
 ld.param.u64 %a0, [out];
 mov.u32 %r0, %tid.x;
 mov.u32 %r1, %ctaid.x;
 mad.lo.u32 %r2, %r1, 256, %r0;
 cvt.rn.f32.u32 %f0, %r2;
 mov.u32 %r3, 0;
loop:
 fma.rn.f32 %f0, %f0, 0f3F800001, 0f3A83126F;
 add.u32 %r3, %r3, 1;
 setp.lt.u32 %p, %r3, 4096;
 @%p bra loop;
 mul.wide.u32 %a1, %r2, 4;
 add.u64 %a2, %a0, %a1;
 st.global.f32 [%a2], %f0;
 ret;
}
"""
            call("cuModuleLoadData", C.byref(module), C.c_char_p(ptx))
            kernel = C.c_void_p()
            call("cuModuleGetFunction", C.byref(kernel), module, b"burn")
            args = (C.c_void_p * 1)(C.cast(C.byref(buffer), C.c_void_p))
        print(f"READY: CUDA {mode} 已启动，分配 {size // 1048576} MiB", flush=True)
        deadline = time.monotonic() + duration if duration else None
        while deadline is None or time.monotonic() < deadline:
            if mode == "compute":
                call("cuLaunchKernel", kernel, 1024, 1, 1, 256, 1, 1, 0, None, args, None)
                call("cuCtxSynchronize")
            else:
                time.sleep(min(1, max(0, deadline - time.monotonic())) if deadline else 1)
    finally:
        if module.value:
            cuda.cuModuleUnload(module)
        if buffer.value:
            cuda.cuMemFree_v2(buffer)
        cuda.cuCtxDestroy_v2(context)


if __name__ == "__main__":
    try:
        run(sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), int(sys.argv[4]))
    except Exception as exc:
        print(f"启动失败：{exc}", file=sys.stderr, flush=True)
        sys.exit(1)
