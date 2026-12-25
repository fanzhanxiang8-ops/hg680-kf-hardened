#!/usr/bin/env python3
"""Sign an HG680-KF OTA bundle manifest with the device HMAC-SHA256 key.
Usage: sign_ota_bundle.py --bundle DIR --key FILE
Writes hmac_sha256=<hex> into DIR/manifest over the canonical fields."""
import argparse,hashlib,hmac,os,re,sys
ap=argparse.ArgumentParser(); ap.add_argument('--bundle',required=True); ap.add_argument('--key',required=True); a=ap.parse_args()
mp=os.path.join(a.bundle,'manifest'); text=open(mp,encoding='utf-8').read(); kv={}
for line in text.splitlines():
    l=line.strip()
    if l and not l.startswith('#') and '=' in l:
        k,v=l.split('=',1); kv[k.strip()]=v.strip()
for k in ['version','kernel','dtb','rootfs','sha256_kernel','sha256_dtb','sha256_rootfs']:
    if not kv.get(k): sys.exit(f'missing {k} in manifest')
canonical=(f"version={kv['version']}\nkernel={kv['kernel']}\ndtb={kv['dtb']}\nrootfs={kv['rootfs']}\n"
           f"sha256_kernel={kv['sha256_kernel'].lower()}\nsha256_dtb={kv['sha256_dtb'].lower()}\nsha256_rootfs={kv['sha256_rootfs'].lower()}\n")
key=bytes.fromhex(open(a.key).read().strip())
if len(key)!=32: sys.exit('key must be 32 bytes hex')
sig=hmac.new(key,canonical.encode(),hashlib.sha256).hexdigest()
lines=[l for l in text.splitlines() if not l.strip().startswith('hmac_sha256=')]
lines.append('hmac_sha256='+sig)
open(mp,'w',encoding='utf-8',newline='\n').write('\n'.join(lines)+'\n')
print('signed',mp,'hmac_sha256='+sig)
