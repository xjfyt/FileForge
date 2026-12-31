#!/usr/bin/env python3
"""Bounded diagnostic metadata only. Never permission to distribute binaries."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import struct
import subprocess

TARGETS = {
    'x86_64-unknown-linux-gnu': ('elf', 62),
    'aarch64-unknown-linux-gnu': ('elf', 183),
    'x86_64-pc-windows-msvc': ('pe', 0x8664),
    'aarch64-pc-windows-msvc': ('pe', 0xaa64),
    'x86_64-apple-darwin': ('macho', 0x01000007),
    'aarch64-apple-darwin': ('macho', 0x0100000c),
}
LINUX_LIBS = {'libc.so.6', 'libm.so.6', 'libgcc_s.so.1', 'libdl.so.2',
              'libpthread.so.0', 'librt.so.1', 'ld-linux-x86-64.so.2', 'ld-linux-aarch64.so.1'}
WINDOWS_LIBS = {x + '.dll' for x in ('kernel32', 'kernelbase', 'ntdll', 'advapi32', 'userenv',
    'ws2_32', 'bcrypt', 'bcryptprimitives', 'user32', 'shell32', 'ole32', 'oleaut32',
    'secur32', 'crypt32', 'iphlpapi', 'psapi', 'dbghelp', 'ucrtbase', 'msvcrt',
    'vcruntime140', 'vcruntime140_1', 'msvcp140', 'concrt140')}
WINDOWS_LIBS |= {'api-ms-win-crt-' + x + '-l1-1-0.dll' for x in ('runtime', 'stdio', 'string',
    'math', 'heap', 'convert', 'locale', 'time', 'filesystem', 'environment', 'utility',
    'conio', 'multibyte', 'private', 'process')}
WINDOWS_LIBS.add('api-ms-win-core-synch-l1-2-0.dll')
WINDOWS_LATE_IMPORTS = {'SetProcessDpiAwarenessContext', 'DeriveCapabilitySidsFromName'}
MAC_LIBS = {'/usr/lib/libSystem.B.dylib', '/usr/lib/libiconv.2.dylib', '/usr/lib/libc++.1.dylib',
    '/usr/lib/libobjc.A.dylib', '/usr/lib/libresolv.9.dylib'}
MAC_LIBS |= {f'/System/Library/Frameworks/{name}.framework/Versions/{version}/{name}'
             for name, version in (('CoreFoundation', 'A'), ('Security', 'A'),
                                   ('SystemConfiguration', 'A'), ('CoreText', 'A'),
                                   ('Foundation', 'C'), ('AppKit', 'C'))}
KNOWN_LIBS = {'elf': LINUX_LIBS, 'pe': WINDOWS_LIBS, 'macho': MAC_LIBS}
MAX_BINARY = 128 * 1024 * 1024
MAX_REPORT = 32 * 1024
UNKNOWN = 'unknown'
FLAVORS = ('default', 'mcp', 'full')
FIELDS = {'schema', 'diagnostic_only', 'distribution_allowed', 'commit', 'target', 'flavor',
          'binary_sha256', 'binary_size', 'format', 'direct_dependencies',
          'unrecognized_dependency_count', 'dependency_evidence', 'delay_imports_present',
          'rpath_count', 'deployment_version', 'max_glibc_version', 'interpreter',
          'rust_version', 'rust_commit', 'llvm_version', 'compiler_version', 'linker_version',
          'sdk_version', 'xcode_version', 'installed_visual_studio_version', 'container_digest', 'build_glibc_version',
          'static_object_provenance', 'transitive_dependencies', 'selected_windows_toolset',
          'notice_coverage'}


def require(value, message):
    if not value:
        raise ValueError(message)


def version(value):
    return isinstance(value, str) and (value == UNKNOWN or re.fullmatch(r'[0-9]{1,4}(?:\.[0-9]{1,4}){1,3}', value) is not None)


def validate(report):
    require(type(report) is dict and set(report) == FIELDS, 'invalid report fields')
    require(type(report['schema']) is int and report['schema'] == 1, 'invalid schema')
    require(report['diagnostic_only'] is True and report['distribution_allowed'] is False, 'not diagnostic-only')
    require(report['target'] in TARGETS and report['format'] == TARGETS[report['target']][0], 'target/format mismatch')
    require(report['flavor'] in FLAVORS, 'invalid flavor')
    for field, length in [('commit', 40), ('binary_sha256', 64)]:
        require(isinstance(report[field], str) and re.fullmatch('[0-9a-f]{' + str(length) + '}', report[field]), 'invalid digest')
    require(report['rust_commit'] == UNKNOWN or (isinstance(report['rust_commit'], str) and re.fullmatch('[0-9a-f]{40}', report['rust_commit'])), 'invalid rust commit')
    require(report['container_digest'] == UNKNOWN or (isinstance(report['container_digest'], str) and re.fullmatch('sha256:[0-9a-f]{64}', report['container_digest'])), 'invalid container digest')
    require(type(report['binary_size']) is int and 0 < report['binary_size'] <= MAX_BINARY, 'invalid binary size')
    for field in ('unrecognized_dependency_count', 'rpath_count'):
        require(type(report[field]) is int and 0 <= report[field] <= 512, 'invalid count')
    require(type(report['delay_imports_present']) is bool, 'invalid delay flag')
    deps = report['direct_dependencies']
    require(type(deps) is list and len(deps) <= 512 and all(type(x) is str and x in KNOWN_LIBS[report['format']] for x in deps), 'nonallowlisted dependency')
    require(deps == sorted(set(deps)), 'noncanonical dependencies')
    for field in ('deployment_version', 'max_glibc_version', 'rust_version', 'llvm_version',
                  'compiler_version', 'linker_version', 'sdk_version', 'xcode_version', 'installed_visual_studio_version', 'build_glibc_version'):
        require(version(report[field]), 'invalid version')
    require(report['interpreter'] in (UNKNOWN, 'ld-linux-x86-64.so.2', 'ld-linux-aarch64.so.1'), 'invalid interpreter')
    require(report['dependency_evidence'] in ('elf-readelf', 'pe-ordinary-import-table', 'macho-load-commands'), 'invalid evidence')
    require(report['dependency_evidence'] == {'elf':'elf-readelf','pe':'pe-ordinary-import-table','macho':'macho-load-commands'}[report['format']], 'format/evidence mismatch')
    for field in ('static_object_provenance', 'transitive_dependencies', 'selected_windows_toolset', 'notice_coverage'):
        require(report[field] == 'not-established', 'unsupported completeness claim')
    require(len(json.dumps(report).encode()) <= MAX_REPORT, 'report too large')


def word(data, offset, code='<I'):
    size = struct.calcsize(code)
    require(0 <= offset <= len(data) - size, 'truncated binary')
    return struct.unpack_from(code, data, offset)[0]


def cstring(data, offset, end):
    require(0 <= offset < end <= len(data), 'invalid string offset')
    stop = data.find(b'\0', offset, min(end, offset + 1024))
    require(stop >= 0, 'unterminated binary string')
    return data[offset:stop].decode('ascii')


def parse_binary(data, target, *, check_windows_baseline=False):
    kind, machine = TARGETS[target]
    require(0 < len(data) <= MAX_BINARY, 'binary size limit')
    result = dict(format=kind, dependencies=[], delay_imports_present=False,
                  rpath_count=0, deployment_version=UNKNOWN, linker_version=UNKNOWN)
    if kind == 'elf':
        require(data[:6] == b'\x7fELF\x02\x01' and word(data,18,'<H') == machine, 'ELF target mismatch')
    elif kind == 'macho':
        require(data[:4] == b'\xcf\xfa\xed\xfe' and word(data,4) == machine, 'Mach-O target mismatch')
        count, span = word(data,16), word(data,20)
        require(count <= 512 and 32 + span <= len(data), 'invalid Mach-O commands')
        cursor = 32
        for _ in range(count):
            cmd, size = word(data,cursor), word(data,cursor+4)
            require(size >= 8 and cursor + size <= 32 + span, 'invalid Mach-O command')
            if cmd in (0xc,0x80000018,0x8000001f,0x20,0x80000023):
                require(size >= 24, 'short dylib command')
                offset = word(data,cursor+8)
                require(offset >= 24, 'invalid dylib offset')
                result['dependencies'].append(cstring(data,cursor+offset,cursor+size))
            elif cmd == 0x8000001c:
                require(size >= 12, 'short rpath command')
                offset = word(data,cursor+8)
                require(offset >= 12, 'invalid rpath offset')
                cstring(data,cursor+offset,cursor+size)
                result['rpath_count'] += 1  # Never retain possibly private rpath strings.
            elif cmd in (0x32,0x24):
                require(size >= (24 if cmd == 0x32 else 16), 'short deployment command')
                if cmd == 0x32:
                    require(word(data,cursor+8) == 1, 'not macOS')
                value = word(data,cursor+(12 if cmd == 0x32 else 8))
                result['deployment_version'] = f'{value >> 16}.{(value >> 8) & 255}.{value & 255}'
            cursor += size
        require(cursor == 32 + span, 'Mach-O command size mismatch')
    else:
        require(data[:2] == b'MZ', 'not PE')
        pe = word(data,0x3c)
        require(data[pe:pe+4] == b'PE\0\0' and word(data,pe+4,'<H') == machine, 'PE target mismatch')
        opt, opt_size = pe+24, word(data,pe+20,'<H')
        require(opt_size >= 112 and opt+opt_size <= len(data) and word(data,opt,'<H') == 0x20b, 'invalid PE optional header')
        if check_windows_baseline:
            require(word(data,opt+68,'<H') == 3, 'PE must use the console subsystem')
            require(word(data,opt+70,'<H') & 0x140 == 0x140, 'PE must enable ASLR and NX')
        result['linker_version'] = f'{data[opt+2]}.{data[opt+3]}'
        section, count = opt+opt_size, word(data,pe+6,'<H')
        require(0 < count <= 96 and section+40*count <= len(data), 'invalid PE sections')
        sections = [(word(data,section+i*40+12), word(data,section+i*40+16), word(data,section+i*40+20)) for i in range(count)]
        def rva(value):
            for base,size,raw in sections:
                if base <= value < base+size:
                    end = raw+size
                    require(end <= len(data), 'truncated PE section')
                    return raw+value-base,end
            raise ValueError('unmapped PE RVA')
        directories = word(data,opt+108)
        require(directories <= 16 and opt_size >= 112+directories*8, 'invalid PE directories')
        if directories > 13:
            result['delay_imports_present'] = bool(word(data,opt+112+13*8))
        if directories > 1 and word(data,opt+120):
            cursor,end = rva(word(data,opt+120))
            for _ in range(513):
                require(cursor+20 <= end, 'truncated imports')
                if not any(data[cursor:cursor+20]):
                    break
                start,string_end = rva(word(data,cursor+12))
                result['dependencies'].append(cstring(data,start,string_end).lower())
                if check_windows_baseline:
                    thunk, thunk_end = rva(word(data,cursor) or word(data,cursor+16))
                    while thunk + 8 <= thunk_end:
                        value = word(data,thunk,'<Q')
                        if not value:
                            break
                        if value < 1 << 63:  # Ordinal imports have the high bit set.
                            hint, name_end = rva(value)
                            name = cstring(data,hint+2,name_end)
                            require(name not in WINDOWS_LATE_IMPORTS,
                                    f'PE imports {name}, unavailable on early Windows 10')
                        thunk += 8
                    else:
                        raise ValueError('unterminated PE import thunk table')
                cursor += 20
            else:
                raise ValueError('too many imports')
    return result


def read_text(path):
    require(path.is_file() and not path.is_symlink() and path.stat().st_size <= 2*1024*1024, 'invalid input report')
    return path.read_text(encoding='utf-8')


def command(*args):
    # Output stays local; never included raw in diagnostics or exceptions.
    try:
        p = subprocess.run(args, capture_output=True, timeout=15, check=False)
        if p.returncode != 0 or len(p.stdout) + len(p.stderr) > 1024*1024:
            return ''
        return (p.stdout+p.stderr).decode('utf-8',errors='replace')
    except (OSError, subprocess.TimeoutExpired):
        return ''


def extract_version(text, pattern):
    match = re.search(pattern,text)
    return match[1] if match and version(match[1]) else UNKNOWN


def collect(binary, target, flavor, commit, inputs, *, check_windows_baseline=False):
    require(binary.is_file() and not binary.is_symlink() and binary.stat().st_size <= MAX_BINARY, 'invalid binary')
    data = binary.read_bytes()
    parsed = parse_binary(data,target,check_windows_baseline=check_windows_baseline)
    kind = parsed['format']
    report = dict(schema=1, diagnostic_only=True, distribution_allowed=False,
        commit=commit,target=target,flavor=flavor,binary_sha256=hashlib.sha256(data).hexdigest(),binary_size=len(data),
        format=kind, direct_dependencies=[], unrecognized_dependency_count=0,
        dependency_evidence={'elf':'elf-readelf','pe':'pe-ordinary-import-table','macho':'macho-load-commands'}[kind],
        delay_imports_present=parsed['delay_imports_present'],rpath_count=parsed['rpath_count'],
        deployment_version=parsed['deployment_version'],max_glibc_version=UNKNOWN,interpreter=UNKNOWN,
        rust_version=UNKNOWN,rust_commit=UNKNOWN,llvm_version=UNKNOWN,compiler_version=UNKNOWN,
        linker_version=parsed['linker_version'],sdk_version=UNKNOWN,xcode_version=UNKNOWN,installed_visual_studio_version=UNKNOWN,
        container_digest=UNKNOWN,build_glibc_version=UNKNOWN,static_object_provenance='not-established',transitive_dependencies='not-established',
        selected_windows_toolset='not-established',notice_coverage='not-established')
    if kind == 'elf':
        parsed['dependencies'] = re.findall(r'\(NEEDED\).*?\[([^\]]+)\]',command('readelf','-d',str(binary)))
        versions = re.findall(r'\bGLIBC_(\d+(?:\.\d+)+)',command('readelf','--version-info',str(binary)))
        if versions:
            report['max_glibc_version'] = max(versions,key=lambda s:tuple(map(int,s.split('.'))))
        headers = command('readelf','-l',str(binary))
        require(parsed['dependencies'] and versions, 'missing ELF dependency/version evidence')
        expected = '/lib/ld-linux-aarch64.so.1' if target.startswith('aarch64') else '/lib64/ld-linux-x86-64.so.2'
        require('Requesting program interpreter: '+expected+']' in headers,'unexpected interpreter')
        report['interpreter'] = expected.rsplit('/',1)[1]
        report['build_glibc_version'] = extract_version(command('getconf','GNU_LIBC_VERSION'),r'^glibc ([0-9.]+)\s*$')
        report['compiler_version'] = extract_version(command('cc','-dumpfullversion'),r'^([0-9.]+)\s*$')
        report['linker_version'] = extract_version(command('ld','--version'),r'^GNU ld[^\n]*? ([0-9]+\.[0-9]+(?:\.[0-9]+)?)\s*(?:\n|$)')
        digests = json.loads(read_text(inputs/'build-container.json'))
        require(type(digests) is list and len(digests) == 1 and type(digests[0]) is str, 'ambiguous container digest')
        match = re.search(r'@(sha256:[0-9a-f]{64})$',digests[0])
        require(match is not None,'invalid container digest')
        report['container_digest'] = match[1]
    elif kind == 'macho':
        report['sdk_version'] = extract_version(command('xcrun','--show-sdk-version'),r'^([0-9.]+)\s*$')
        report['xcode_version'] = extract_version(command('xcodebuild','-version'),r'^Xcode ([0-9.]+)\s*(?:\n|$)')
        report['compiler_version'] = extract_version(command('xcrun','clang','--version'),r'^Apple clang version ([0-9.]+)\s')
    # Exact MSVC selection and link inputs intentionally remain unknown. Do not
    # confuse installed VS instances with the compiler/linker chosen by rustc.
    rust = read_text(inputs/'rustc.txt')
    report['rust_version'] = extract_version(rust,r'^rustc ([0-9.]+) ')
    report['llvm_version'] = extract_version(rust,r'(?m)^LLVM version: ([0-9.]+)$')
    match = re.search(r'(?m)^commit-hash: ([0-9a-f]{40})$',rust)
    if match:
        report['rust_commit'] = match[1]
    require(report['rust_version'] != UNKNOWN and report['rust_commit'] != UNKNOWN and report['llvm_version'] != UNKNOWN, 'missing Rust identity')
    names = parsed['dependencies']
    require(len(names) <= 512,'too many dependencies')
    report['direct_dependencies'] = sorted(set(names) & KNOWN_LIBS[kind])
    report['unrecognized_dependency_count'] = len(set(names)-KNOWN_LIBS[kind])
    require(hashlib.sha256(binary.read_bytes()).hexdigest() == report['binary_sha256'], 'binary changed during inspection')
    validate(report)
    return report


def write_report(report,output):
    validate(report)
    require(output.name == 'runtime-audit.json', 'output must be explicit audit filename')
    # Exclusive creation prevents stale artifacts/symlink overwrite.
    with output.open('x',encoding='utf-8') as destination:
        destination.write(json.dumps(report,indent=2,sort_keys=True)+'\n')


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary',type=Path,required=True)
    parser.add_argument('--target',choices=TARGETS,required=True)
    parser.add_argument('--flavor',choices=FLAVORS,required=True)
    parser.add_argument('--commit',required=True)
    parser.add_argument('--inputs',type=Path,default=Path('dist'))
    parser.add_argument('--output',type=Path,default=Path('dist/runtime-audit.json'))
    args=parser.parse_args()
    try:
        write_report(collect(args.binary,args.target,args.flavor,args.commit,args.inputs),args.output)
    except (OSError,ValueError,KeyError,UnicodeError,struct.error):
        # Do not leak raw parser/tool errors, private paths or source text.
        print('Runtime diagnostic rejected or unavailable; distribution remains blocked.')
        return 1
    print('Runtime diagnostic metadata written; static provenance and permission remain unresolved.')
    return 0


if __name__=='__main__':
    raise SystemExit(main())
