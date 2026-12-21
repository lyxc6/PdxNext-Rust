# VS Code 调试卡死 / Panic 报错提取指南

当用户在 VS Code（`cppvsdbg` / `vsdbg`）中调试 `PdxNext-Rust` 遇到卡死、崩溃或 `debug_assert!` / `panic!` 被调试器断下时，**不要先问用户要 Debug Console 截图或堆栈**。按本指南直接从挂起的 `pdxnext-rust.exe` 进程内存与 PDB 符号里提取调用堆栈。

## 适用现象

- `Get-Process -Name pdxnext-rust` 能看到进程，且 `Responding` 为 `False`。
- `vsdbg` 进程正在运行，说明调试器已把进程断在断点 / 异常 / `panic!` 处。
- `%LOCALAPPDATA%\PdxNext-Rust\data`、`CrashDumps`、Windows 应用事件日志和 `evidence/logs` 中**没有**本次报错日志（因为 `vsdbg` 拦截了未捕获异常/panic，进程尚未退出写 dump）。

## 第 1 步：确认调试进程状态

```powershell
Get-Process -ErrorAction SilentlyContinue |
  Where-Object { $_.ProcessName -match "pdxnext|vsdbg" } |
  Select-Object Id, ProcessName, Responding, CPU, StartTime
```

先做一次静态排除（可选）：

```powershell
cargo check --all-targets
```

如果编译 0 错误，就基本可以确定是运行时 panic / 异常 / 死锁。

## 第 2 步：用 Python `ctypes` + `dbghelp.dll` 直接抓符号化堆栈

关键要点（踩坑记录）：

1. **不要传 `SYMOPT_DEFERRED_LOADS`（`0x4`）**：只设置 `SYMOPT_LOAD_LINES | SYMOPT_UNDNAME`（`0x00000010 | 0x00000002`），否则 `SymFromAddr` 会返回空符号或 `<err=126>`。
2. **用假句柄离线加载 PDB**：`sym_hp = ctypes.c_void_p(0x1234)`，调用 `SymInitialize(sym_hp, sym_dir, False)` + `SymLoadModuleEx(sym_hp, None, exe_path, None, base, mod_size, None, 0)`，绕开正在附着目标进程的 `vsdbg`。
3. **只读打开目标进程和线程**：`PROCESS_VM_READ | PROCESS_QUERY_INFORMATION` 与 `THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION`，不需要写权限或中断目标，不会破坏用户当前的 VS Code 调试现场。
4. **重点检查主线程（`tids[0]`）和 `RIP` 落在 `pdxnext-rust.exe` 模块区间内的线程**，在 `RSP` 之上扫描 32KB–128KB 栈内存，筛选落回模块地址空间的返回地址并调用 `SymFromAddr` + `SymGetLineFromAddr64`。

可直接复制执行（PowerShell）：

```powershell
@'
import ctypes, ctypes.wintypes as wt, struct, subprocess, sys

out = subprocess.check_output(
    ["powershell", "-NoProfile", "-Command",
     "Get-Process -Name pdxnext-rust -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Id"],
    text=True
).strip()
if not out:
    print("No pdxnext-rust process running.")
    sys.exit(1)
pid = int(out.splitlines()[0].strip())
print(f"Target PID: {pid}")

k32 = ctypes.windll.kernel32
dbg = ctypes.windll.dbghelp

PROCESS_VM_READ = 0x0010
PROCESS_QUERY_INFORMATION = 0x0400
THREAD_GET_CONTEXT = 0x0008
THREAD_QUERY_INFORMATION = 0x0040
TH32CS_SNAPTHREAD = 0x00000004
TH32CS_SNAPMODULE = 0x00000008
CONTEXT_FULL = 0x0010000B

class MODULEENTRY32(ctypes.Structure):
    _fields_ = [
        ("dwSize", wt.DWORD), ("th32ModuleID", wt.DWORD), ("th32ProcessID", wt.DWORD),
        ("GlblcntUsage", wt.DWORD), ("ProccntUsage", wt.DWORD),
        ("modBaseAddr", ctypes.c_void_p), ("modBaseSize", wt.DWORD),
        ("hModule", wt.HMODULE), ("szModule", ctypes.c_char * 256), ("szExePath", ctypes.c_char * 260),
    ]

class THREADENTRY32(ctypes.Structure):
    _fields_ = [
        ("dwSize", wt.DWORD), ("cntUsage", wt.DWORD), ("th32ThreadID", wt.DWORD),
        ("th32OwnerProcessID", wt.DWORD), ("tpBasePri", wt.LONG), ("tpDeltaPri", wt.LONG),
        ("dwFlags", wt.DWORD),
    ]

class CONTEXT64(ctypes.Structure):
    _fields_ = [
        ("P1Home", ctypes.c_uint64), ("P2Home", ctypes.c_uint64), ("P3Home", ctypes.c_uint64),
        ("P4Home", ctypes.c_uint64), ("P5Home", ctypes.c_uint64), ("P6Home", ctypes.c_uint64),
        ("ContextFlags", wt.DWORD), ("MxCsr", wt.DWORD),
        ("SegCs", wt.WORD), ("SegDs", wt.WORD), ("SegEs", wt.WORD),
        ("SegFs", wt.WORD), ("SegGs", wt.WORD), ("SegSs", wt.WORD),
        ("EFlags", wt.DWORD),
        ("Dr0", ctypes.c_uint64), ("Dr1", ctypes.c_uint64), ("Dr2", ctypes.c_uint64),
        ("Dr3", ctypes.c_uint64), ("Dr6", ctypes.c_uint64), ("Dr7", ctypes.c_uint64),
        ("Rax", ctypes.c_uint64), ("Rcx", ctypes.c_uint64), ("Rdx", ctypes.c_uint64), ("Rbx", ctypes.c_uint64),
        ("Rsp", ctypes.c_uint64), ("Rbp", ctypes.c_uint64), ("Rsi", ctypes.c_uint64), ("Rdi", ctypes.c_uint64),
        ("R8", ctypes.c_uint64), ("R9", ctypes.c_uint64), ("R10", ctypes.c_uint64), ("R11", ctypes.c_uint64),
        ("R12", ctypes.c_uint64), ("R13", ctypes.c_uint64), ("R14", ctypes.c_uint64), ("R15", ctypes.c_uint64),
        ("Rip", ctypes.c_uint64), ("_pad", ctypes.c_byte * 2048),
    ]

class SYMBOL_INFO(ctypes.Structure):
    _fields_ = [
        ("SizeOfStruct", wt.ULONG), ("TypeIndex", wt.ULONG), ("Reserved", ctypes.c_uint64 * 2),
        ("Index", wt.ULONG), ("Size", wt.ULONG), ("ModBase", ctypes.c_uint64), ("Flags", wt.ULONG),
        ("Value", ctypes.c_uint64), ("Address", ctypes.c_uint64), ("Register", wt.ULONG),
        ("Scope", wt.ULONG), ("Tag", wt.ULONG), ("NameLen", wt.ULONG), ("MaxNameLen", wt.ULONG),
        ("Name", ctypes.c_char * 1024),
    ]

class IMAGEHLP_LINE64(ctypes.Structure):
    _fields_ = [
        ("SizeOfStruct", wt.DWORD), ("Key", ctypes.c_void_p), ("LineNumber", wt.DWORD),
        ("FileName", ctypes.c_char_p), ("Address", ctypes.c_uint64),
    ]

k32.OpenProcess.restype = wt.HANDLE
k32.OpenThread.restype = wt.HANDLE
k32.CreateToolhelp32Snapshot.restype = wt.HANDLE
dbg.SymLoadModuleEx.restype = ctypes.c_uint64
dbg.SymLoadModuleEx.argtypes = [wt.HANDLE, wt.HANDLE, ctypes.c_char_p, ctypes.c_char_p, ctypes.c_uint64, wt.DWORD, ctypes.c_void_p, wt.DWORD]
dbg.SymFromAddr.argtypes = [wt.HANDLE, ctypes.c_uint64, ctypes.POINTER(ctypes.c_uint64), ctypes.POINTER(SYMBOL_INFO)]
dbg.SymFromAddr.restype = wt.BOOL
dbg.SymGetLineFromAddr64.argtypes = [wt.HANDLE, ctypes.c_uint64, ctypes.POINTER(wt.DWORD), ctypes.POINTER(IMAGEHLP_LINE64)]
dbg.SymGetLineFromAddr64.restype = wt.BOOL

snap = k32.CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid)
me = MODULEENTRY32(); me.dwSize = ctypes.sizeof(MODULEENTRY32)
k32.Module32First(snap, ctypes.byref(me))
base, mod_size, exe_path = me.modBaseAddr, me.modBaseSize, me.szExePath
k32.CloseHandle(snap)
print(f"Module: {exe_path.decode(errors='replace')} base={base:#x} size={mod_size:#x}")

sym_hp = ctypes.c_void_p(0x1234)
dbg.SymSetOptions(0x00000010 | 0x00000002)  # SYMOPT_LOAD_LINES | SYMOPT_UNDNAME
dbg.SymInitialize(sym_hp, exe_path.rsplit(b"\\", 1)[0], False)
dbg.SymLoadModuleEx(sym_hp, None, exe_path, None, base, mod_size, None, 0)

def symbolize(addr):
    if not (base <= addr < base + mod_size):
        return f"{addr:#x} <external>"
    si = SYMBOL_INFO(); si.SizeOfStruct = 88; si.MaxNameLen = 1024
    disp = ctypes.c_uint64(0)
    name = "<unknown>"
    if dbg.SymFromAddr(sym_hp, addr, ctypes.byref(disp), ctypes.byref(si)):
        name = si.Name.decode("utf-8", errors="replace")
    li = IMAGEHLP_LINE64(); li.SizeOfStruct = ctypes.sizeof(IMAGEHLP_LINE64)
    ld = wt.DWORD(0)
    if dbg.SymGetLineFromAddr64(sym_hp, addr, ctypes.byref(ld), ctypes.byref(li)):
        return f"{name}+{disp.value:#x} @ {(li.FileName or b'').decode('utf-8','replace')}:{li.LineNumber}"
    return f"{name}+{disp.value:#x}"

hp = k32.OpenProcess(PROCESS_VM_READ | PROCESS_QUERY_INFORMATION, False, pid)
snap = k32.CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)
te = THREADENTRY32(); te.dwSize = ctypes.sizeof(THREADENTRY32)
tids = []
if k32.Thread32First(snap, ctypes.byref(te)):
    while True:
        if te.th32OwnerProcessID == pid:
            tids.append(te.th32ThreadID)
        if not k32.Thread32Next(snap, ctypes.byref(te)):
            break
k32.CloseHandle(snap)

for idx, tid in enumerate(tids):
    ht = k32.OpenThread(THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION, False, tid)
    if not ht:
        continue
    ctx = CONTEXT64(); ctx.ContextFlags = CONTEXT_FULL
    ok = k32.GetThreadContext(ht, ctypes.byref(ctx))
    k32.CloseHandle(ht)
    if not ok:
        continue
    if idx == 0 or (base <= ctx.Rip < base + mod_size):
        print(f"\n--- TID {tid} (idx={idx}) RIP={ctx.Rip:#x} RSP={ctx.Rsp:#x} ---")
        print(f"  RIP: {symbolize(ctx.Rip)}")
        buf = ctypes.create_string_buffer(65536)
        read = ctypes.c_size_t(0)
        if k32.ReadProcessMemory(hp, ctypes.c_void_p(ctx.Rsp), buf, 65536, ctypes.byref(read)):
            data = buf.raw[:read.value]
            seen = set()
            frames = []
            for off in range(0, len(data) - 8, 8):
                val = struct.unpack_from("<Q", data, off)[0]
                if base <= val < base + mod_size and val not in seen:
                    s = symbolize(val)
                    if any(k in s for k in ("pdxnext_rust", "panic", "assert", "borrow", "unwrap", "gpui")):
                        seen.add(val)
                        frames.append(s)
                        if len(frames) >= 30:
                            break
            for i, f in enumerate(frames):
                print(f"  #{i:02d} {f}")
k32.CloseHandle(hp)
'@ | python -
```

## 第 3 步：根据堆栈定位并直接修复

- 如果栈顶出现 `panic_handler` / `panic_fmt`，看紧接其下的**第一个业务或框架帧**（例如 `gpui::window::a11y::A11yNodeBuilder::can_push`），直接打开对应源码行号看 `debug_assert!` / `panic!` 条件。
- **常见 GPUI 坑速查**：
  - `Duplicate a11y node id`：共享辅助函数（如 `filter_chip`、`styled_text`）里调用了 `Label::new(...)` 但缺少 `#[track_caller]`，或在同一帧内渲染了多次同一个没有独立 `ElementId` 的控件。修复方式：给辅助函数加 `#[track_caller]`，或在已有 `.role(Role::Button).aria_label(...)` 的容器内直接用 `div().child(text)` 替代嵌套 `Label::new(...)`。
- 如果是在 `prepaint` 阶段而非 `render` 阶段触发 panic，栈上可能没有直接出现 `pdxnext_rust::` 帧，需要结合最近改动的新渲染控件和框架帧的源码条件倒推。

## 第 4 步：什么情况下才需要问用户

只有以下条件全部满足时才请用户提供信息：

- 进程已经退出（无法抓内存堆栈），且
- `CrashDumps`、Windows 应用事件日志、应用数据目录均无记录，且
- 本地 `cargo check` / `cargo test` 无法复现。

## 维护规则

- 本文件放在 `docs/` 根目录，已在 [README.md](README.md) 和根 `AGENTS.md` 建立索引。
- 后续如果发现更可靠的取证方法（例如安装 `cdb` / `llvm-symbolizer` 或新增崩溃日志钩子），直接更新本文即可。
