#!/usr/bin/env python3
"""Offline diagnostic-only runtime report tests; no real license approval."""
import copy
import hashlib
import json
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
import runtime_audit as audit


def pe(machine=0x8664,name='KERNEL32.dll',delay=False,symbol='GetLastError'):
    data=bytearray(1024)
    data[:2]=b'MZ'
    struct.pack_into('<I',data,0x3c,0x80)
    data[0x80:0x84]=b'PE\0\0'
    struct.pack_into('<H',data,0x84,machine)
    struct.pack_into('<H',data,0x86,1)
    struct.pack_into('<H',data,0x94,240)
    opt=0x98
    struct.pack_into('<H',data,opt,0x20b)
    struct.pack_into('<HH',data,opt+68,3,0x140)
    struct.pack_into('<I',data,opt+108,16)
    struct.pack_into('<I',data,opt+120,0x1000)
    struct.pack_into('<I',data,opt+112+13*8,0x1100 if delay else 0)
    sec=opt+240
    struct.pack_into('<III',data,sec+12,0x1000,512,512)
    struct.pack_into('<I',data,512+12,0x1080)
    struct.pack_into('<I',data,512,0x10c0)
    struct.pack_into('<Q',data,704,0x1100)
    encoded=symbol.encode()+b'\0'
    data[770:770+len(encoded)]=encoded
    encoded=name.encode()+b'\0'
    data[640:640+len(encoded)]=encoded
    return bytes(data)


def macho(machine=0x01000007,name='/usr/lib/libSystem.B.dylib'):
    encoded=name.encode()+b'\0'
    size=(24+len(encoded)+7)//8*8
    dylib=bytearray(size)
    struct.pack_into('<III',dylib,0,0xc,size,24)
    dylib[24:24+len(encoded)]=encoded
    build=struct.pack('<IIIIII',0x32,24,1,0xc0000,0xf0000,0)
    rpath=struct.pack('<IIII',0x8000001c,16,12,0)
    header=struct.pack('<IIIIIIII',0xfeedfacf,machine,0,2,3,len(dylib)+len(build)+len(rpath),0,0)
    return header+dylib+build+rpath


def elf(machine=62):
    data=bytearray(64)
    data[:6]=b'\x7fELF\x02\x01'
    struct.pack_into('<H',data,18,machine)
    return bytes(data)


class RuntimeAuditTests(unittest.TestCase):
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root=Path(self.temp.name)
        self.binary=self.root/'program'
        (self.root/'rustc.txt').write_text('rustc 1.98.1 (48a229cea 2026-09-01)\ncommit-hash: '+'a'*40+'\nLLVM version: 22.1.8\n')
        (self.root/'build-container.json').write_text(json.dumps(['quay.io/example@sha256:'+'b'*64]))

    def collect(self,target='x86_64-pc-windows-msvc',data=None,flavor='default'):
        self.binary.write_bytes(data if data is not None else pe())
        def command(*args):
            if args[:2]==('readelf','-d'):return '(NEEDED) Shared library: [libc.so.6]\n(NEEDED) Shared library: [libgcc_s.so.1]'
            if args[:2]==('readelf','--version-info'):return 'GLIBC_2.17 GLIBC_2.28'
            if args[:2]==('readelf','-l'):
                loader='/lib/ld-linux-aarch64.so.1' if target.startswith('aarch64') else '/lib64/ld-linux-x86-64.so.2'
                return '[Requesting program interpreter: '+loader+']'
            if args[:2]==('cc','-dumpfullversion'):return '14.2.1\n'
            if args[:2]==('ld','--version'):return 'GNU ld (GNU Binutils) 2.43\n'
            if args[:2]==('xcrun','--show-sdk-version'):return '15.2\n'
            return ''
        with patch.object(audit,'command',side_effect=command):
            return audit.collect(self.binary,target,flavor,'c'*40,self.root)

    def test_six_targets_and_two_flavors(self):
        for target,(kind,machine) in audit.TARGETS.items():
            for flavor in ('default','mcp'):
                with self.subTest(target=target,flavor=flavor):
                    data={'pe':pe,'elf':elf,'macho':macho}[kind](machine)
                    result=self.collect(target,data,flavor)
                    audit.validate(result)
                    self.assertEqual(result['binary_sha256'],hashlib.sha256(data).hexdigest())
                    self.assertFalse(result['distribution_allowed'])
                    self.assertEqual(result['static_object_provenance'],'not-established')
                    self.assertNotIn(str(self.root),json.dumps(result))

    def test_pe_ucrt_and_msvc_are_evidence_not_approval(self):
        for name in ('ucrtbase.dll','vcruntime140.dll'):
            r=self.collect(data=pe(name=name,delay=True))
            self.assertEqual(r['direct_dependencies'],[name])
            self.assertTrue(r['delay_imports_present'])
            self.assertFalse(r['distribution_allowed'])

    def test_core_text_recognizes_only_the_system_install_name_on_both_architectures(self):
        system = '/System/Library/Frameworks/CoreText.framework/Versions/A/CoreText'
        for arch, machine in [('aarch64', 0x0100000c), ('x86_64', 0x01000007)]:
            for name in (system, system.replace('/A/', '/B/'), '@rpath/CoreText.framework/CoreText',
                         '/Library/Frameworks/CoreText.framework/Versions/A/CoreText'):
                with self.subTest(arch=arch, name=name):
                    report = self.collect(arch + '-apple-darwin', macho(machine, name))
                    self.assertEqual(report['direct_dependencies'], [system] if name == system else [])
                    self.assertEqual(report['unrecognized_dependency_count'], int(name != system))
                    self.assertEqual(report['deployment_version'], '12.0.0')
                    self.assertEqual(report['rpath_count'], 1)
                    self.assertFalse(report['distribution_allowed'])
                    if name != system:
                        self.assertNotIn(name, json.dumps(report))

    def test_macos_framework_version_is_specific_to_each_system_install_name(self):
        for arch, machine in [('aarch64', 0x0100000c), ('x86_64', 0x01000007)]:
            for framework, version in [('Foundation', 'C'), ('AppKit', 'C'), ('CoreFoundation', 'A')]:
                base = f'/System/Library/Frameworks/{framework}.framework/Versions'
                system = f'{base}/{version}/{framework}'
                wrong = 'A' if version == 'C' else 'C'
                for name in (system, f'{base}/{wrong}/{framework}',
                             f'{base}/Current/{framework}', f'@rpath/{framework}.framework/{framework}',
                             system.replace('/System/Library/', '/Library/')):
                    with self.subTest(arch=arch, name=name):
                        report = self.collect(arch + '-apple-darwin', macho(machine, name))
                        self.assertEqual(report['direct_dependencies'], [system] if name == system else [])
                        self.assertEqual(report['unrecognized_dependency_count'], int(name != system))
                        self.assertFalse(report['distribution_allowed'])
                        if name != system:
                            self.assertNotIn(name, json.dumps(report))

    def test_unknown_private_dependency_is_counted_not_exported(self):
        r=self.collect(data=pe(name='C:/Users/private/secret.dll'))
        self.assertEqual(r['direct_dependencies'],[])
        self.assertEqual(r['unrecognized_dependency_count'],1)
        self.assertNotIn('secret',json.dumps(r))
        r=self.collect('x86_64-apple-darwin',macho(name='/Users/private/secret.dylib'))
        self.assertEqual(r['unrecognized_dependency_count'],1)
        self.assertEqual(r['rpath_count'],1)
        self.assertNotIn('/Users',json.dumps(r))

    def test_architecture_and_format_mismatch(self):
        for data in (pe(0xaa64),macho(),b'random',pe()[:200]):
            with self.subTest(data=data[:8]),self.assertRaises(ValueError):
                self.collect(data=data)

    def test_macho_command_and_string_bounds(self):
        data=bytearray(macho())
        struct.pack_into('<I',data,36,0xffffff)
        with self.assertRaises(ValueError):self.collect('x86_64-apple-darwin',bytes(data))
        data=bytearray(macho())
        struct.pack_into('<I',data,40,1)
        with self.assertRaises(ValueError):self.collect('x86_64-apple-darwin',bytes(data))

    def test_pe_unmapped_and_truncated_imports(self):
        for offset,value in [(0x98+120,0xffff),(512+12,0xffff)]:
            data=bytearray(pe());struct.pack_into('<I',data,offset,value)
            with self.subTest(offset=offset),self.assertRaises(ValueError):self.collect(data=bytes(data))

    def test_windows_release_loader_checks(self):
        target='x86_64-pc-windows-msvc'
        audit.parse_binary(pe(),target,check_windows_baseline=True)
        with self.assertRaisesRegex(ValueError,'unavailable on early Windows 10'):
            audit.parse_binary(pe(symbol='DeriveCapabilitySidsFromName'),target,
                               check_windows_baseline=True)
        data=bytearray(pe())
        struct.pack_into('<H',data,0x98+70,0x40)
        with self.assertRaisesRegex(ValueError,'ASLR and NX'):
            audit.parse_binary(data,target,check_windows_baseline=True)

    def test_schema_rejects_claims_unknown_fields_and_private_paths(self):
        base=self.collect()
        changes=[{'extra':'secret'},{'distribution_allowed':True},{'static_object_provenance':'complete'},
                 {'compiler_version':'/home/private/tool'},{'direct_dependencies':['/tmp/private.dll']},
                 {'target':'aarch64-apple-darwin'},{'flavor':'secret'}, {'commit':'bad'},
                 {'binary_sha256':'bad'}, {'binary_size':True},{'rust_commit':'/private'},
                 {'container_digest':'https://private/token'},{'rpath_count':513}]
        for change in changes:
            with self.subTest(change=change),self.assertRaises(ValueError):
                r=copy.deepcopy(base);r.update(change);audit.validate(r)

    def test_output_whitelist_and_exclusive_creation(self):
        report=self.collect()
        for name in ('fileforge.exe','anything.json','runtime-audit.zip'):
            with self.subTest(name=name),self.assertRaises(ValueError):audit.write_report(report,self.root/name)
        out=self.root/'runtime-audit.json';audit.write_report(report,out)
        self.assertEqual(set(json.loads(out.read_text())),audit.FIELDS)
        with self.assertRaises(FileExistsError):audit.write_report(report,out)

    def test_symlink_output_rejected(self):
        report=self.collect()
        target=self.root/'existing.txt';target.write_text('unchanged')
        output=self.root/'runtime-audit.json'
        try:
            output.symlink_to(target)
        except OSError:
            self.skipTest('host does not permit test symlinks')
        with self.assertRaises(FileExistsError):audit.write_report(report,output)
        self.assertEqual(target.read_text(),'unchanged')

    def test_cli_failure_has_no_private_path_or_output(self):
        self.binary.write_bytes(b'bad')
        output=self.root/'runtime-audit.json'
        p=subprocess.run([sys.executable,'-O',str(Path(audit.__file__)),
            '--binary',str(self.binary),'--target','x86_64-pc-windows-msvc',
            '--flavor','default','--commit','c'*40,'--output',str(output)],capture_output=True,text=True)
        self.assertEqual(p.returncode,1)
        self.assertNotIn(str(self.root),p.stdout+p.stderr)
        self.assertFalse(output.exists())

    def test_binary_size_limit(self):
        with patch.object(audit,'MAX_BINARY',8),self.assertRaises(ValueError):self.collect()

    def test_missing_rust_or_elf_metadata_fails(self):
        (self.root/'rustc.txt').unlink()
        with self.assertRaises(ValueError):self.collect()
        self.binary.write_bytes(elf())
        with patch.object(audit,'command',return_value=''),self.assertRaises(ValueError):
            audit.collect(self.binary,'x86_64-unknown-linux-gnu','default','c'*40,self.root)

    def test_invalid_container_and_missing_selection_explicit(self):
        (self.root/'build-container.json').write_text('["https://private/token"]')
        with self.assertRaises(ValueError):self.collect('x86_64-unknown-linux-gnu',elf())
        report=self.collect()
        self.assertEqual(report['selected_windows_toolset'],'not-established')
        self.assertEqual(report['sdk_version'],'unknown')

    def test_malicious_tool_output_not_serialized(self):
        self.binary.write_bytes(macho())
        with patch.object(audit,'command',return_value='/home/private/API_SECRET=abc'):
            r=audit.collect(self.binary,'x86_64-apple-darwin','default','c'*40,self.root)
        self.assertEqual(r['sdk_version'],'unknown')
        self.assertNotIn('API_SECRET',json.dumps(r))

    def test_current_ci_only_uploads_explicit_runtime_json(self):
        text=(Path(__file__).resolve().parents[1]/'.github/workflows/six-target-build.yml').read_text()
        self.assertIn('DISTRIBUTION_ENABLED: ${{ needs.plan.outputs.publish }}',text)
        release_upload=text.split('      - name: Upload tested build archive\n')[1].split('\n  verify-assets:')[0]
        self.assertIn("if: env.DISTRIBUTION_ENABLED == 'true'",release_upload)
        marker='      - name: Preserve runtime metadata only\n'
        self.assertEqual(text.count(marker),1)
        step=text.split(marker)[1].split('      - name:')[0]
        self.assertIn('path: dist/runtime-audit.json',step)
        self.assertNotIn('**',step)
        self.assertNotIn('always()',step)
        self.assertIn('if-no-files-found: error',step)


if __name__=='__main__':
    unittest.main()
