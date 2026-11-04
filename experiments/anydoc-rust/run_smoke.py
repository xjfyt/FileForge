"""Linux-only trusted synthetic-fixture POC. Not a production file sandbox."""
import ctypes
import errno
import json
import io
import zipfile
import os
from pathlib import Path
import resource
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent
FIXTURES = ROOT / "generated"
LIB = ctypes.CDLL("libseccomp.so.2", use_errno=True)
LIB.seccomp_init.argtypes = [ctypes.c_uint32]
LIB.seccomp_init.restype = ctypes.c_void_p
LIB.seccomp_syscall_resolve_name.argtypes = [ctypes.c_char_p]
LIB.seccomp_syscall_resolve_name.restype = ctypes.c_int
LIB.seccomp_rule_add.argtypes = [ctypes.c_void_p, ctypes.c_uint32, ctypes.c_int, ctypes.c_uint]
LIB.seccomp_load.argtypes = [ctypes.c_void_p]
LIB.seccomp_release.argtypes = [ctypes.c_void_p]

def restrict():
    resource.setrlimit(resource.RLIMIT_AS, (1024**3, 1024**3))
    resource.setrlimit(resource.RLIMIT_CPU, (10, 10))
    resource.setrlimit(resource.RLIMIT_FSIZE, (8 * 1024**2, 8 * 1024**2))
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    resource.setrlimit(resource.RLIMIT_NOFILE, (32, 32))
    # Fail closed if Linux cannot install the deny rules. No inherited sockets.
    context = LIB.seccomp_init(0x7FFF0000)  # SCMP_ACT_ALLOW
    if not context:
        raise RuntimeError("seccomp_init failed")
    try:
        for name in (b"socket", b"socketpair", b"connect", b"sendto", b"sendmsg", b"sendmmsg", b"io_uring_setup"):
            syscall = LIB.seccomp_syscall_resolve_name(name)
            if syscall < 0 or LIB.seccomp_rule_add(context, 0x00050000 | errno.EPERM, syscall, 0):
                raise RuntimeError("seccomp rule failed")
        if LIB.seccomp_load(context):
            raise RuntimeError("seccomp_load failed")
    finally:
        LIB.seccomp_release(context)

def invoke(command, data=b""):
    with tempfile.TemporaryFile() as output, tempfile.TemporaryFile() as errors:
        try:
            result = subprocess.run(command, input=data, stdout=output, stderr=errors,
                                    timeout=20, preexec_fn=restrict, close_fds=True,
                                    env={"LANG": "C.UTF-8", "PATH": "/usr/bin:/bin"})
            code = result.returncode
        except subprocess.TimeoutExpired:
            code = "wall_timeout"
        output.seek(0)
        errors.seek(0)
        return code, output.read().decode("utf-8", errors="replace"), errors.read().decode("utf-8", errors="replace")

def main():
    binary = str(ROOT / "target/debug/fileforge-anydoc-poc")
    results = []
    # Assert the child truly cannot create an internet socket, not merely that
    # the happy-path document happens not to issue a request.
    check = "import socket,errno\ntry: socket.socket()\nexcept OSError as e: assert e.errno == errno.EPERM; print('NETWORK_DENIED')\nelse: raise RuntimeError('network available')"
    code, out, err = invoke([sys.executable, "-c", check])
    assert code == 0 and "NETWORK_DENIED" in out, (code, out, err)
    results.append({"test": "network_denied", "passed": True})
    limits_code = "import resource,json; print(json.dumps({str(k): resource.getrlimit(k) for k in [resource.RLIMIT_AS,resource.RLIMIT_CPU,resource.RLIMIT_FSIZE,resource.RLIMIT_CORE,resource.RLIMIT_NOFILE]}))"
    code, out, err = invoke([sys.executable, "-c", limits_code])
    limits = json.loads(out)
    expected = {str(resource.RLIMIT_AS): [1024**3]*2, str(resource.RLIMIT_CPU): [10]*2, str(resource.RLIMIT_FSIZE): [8*1024**2]*2, str(resource.RLIMIT_CORE): [0]*2, str(resource.RLIMIT_NOFILE): [32]*2}
    results.append({"test": "enforced_rlimits", "passed": code == 0 and limits == expected, "limits": limits})
    cases = [
        ("docx", "fixtures/sample.docx", "MARKER_DOCX_731", None),
        ("pdf", "fixtures/sample.pdf", "MARKER_PDF_731", None),
        ("docx", "edge/broken.docx", None, "malformed:"),
        ("pdf", "edge/scan.pdf", None, "needsOcr:"),
    ]
    for fmt, relative, marker, expected_error in cases:
        code, out, err = invoke([binary, fmt], (FIXTURES / relative).read_bytes())
        passed = (code == 0 and marker in out.replace("\\", "")) if marker else (code == 1 and expected_error in err and not out)
        results.append({"test": relative, "passed": passed, "exit_code": code, "stdout_bytes": len(out.encode()), "stderr": err, "markdown": out})
    code, out, err = invoke([binary, "pdf"], b"x" * (8 * 1024**2 + 1))
    results.append({"test": "input_limit", "passed": code == 1 and err.strip() == "input_limit" and not out})
    code, out, err = invoke([binary, "pptx"])
    results.append({"test": "unsupported_format", "passed": code == 1 and err.strip() == "unsupported_format" and not out})
    expanded = io.BytesIO()
    with zipfile.ZipFile(FIXTURES / "fixtures/sample.docx") as source, zipfile.ZipFile(expanded, "w", compression=zipfile.ZIP_DEFLATED) as output:
        for item in source.infolist():
            data = source.read(item.filename)
            if item.filename == "word/document.xml":
                data = b'<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>' + b"a" * (4*1024**2+1) + b"</w:t></w:r></w:p></w:body></w:document>"
            output.writestr(item.filename, data)
    code, out, err = invoke([binary, "docx"], expanded.getvalue())
    results.append({"test": "output_limit_after_parse", "passed": code == 1 and err.strip() == "output_limit" and not out, "compressed_input_bytes": len(expanded.getvalue()), "stderr": err})
    (ROOT / "results.json").write_text(json.dumps(results, indent=2, ensure_ascii=False) + "\n")
    print(json.dumps([{k: v for k, v in r.items() if k not in ("markdown", "stderr")} for r in results], indent=2))
    return 0 if all(r["passed"] for r in results) else 1

if __name__ == "__main__":
    raise SystemExit(main())
