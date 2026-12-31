# Tries the two levels of keys of ADR-9PHF with the rauc program of the image build and throwaway keys.
# Run it in the build container, with no network, and the work folder of the build at /w.
set -u
export HOME=/tmp; cd /tmp; R=$(ls /w/sdk/sysdrv/source/buildroot/*/output/host/bin/rauc | tail -1); $R --version; openssl version
ec() { openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-384 -out $1 2>/dev/null; }
root() { ec $1-key.pem; openssl req -x509 -new -key $1-key.pem -days 10950 -subj "/O=SkellyVision/CN=$1" -addext "basicConstraints=critical,CA:TRUE,pathlen:0" -addext "keyUsage=critical,keyCertSign,cRLSign" -config /dev/stdin -out $1.pem <<C
[req]
distinguished_name=dn
[dn]
C
}
leaf() { ec $2-key.pem; openssl req -new -key $2-key.pem -subj "/O=SkellyVision/CN=$2" -out $2.csr; printf 'basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\nsubjectKeyIdentifier=hash\nauthorityKeyIdentifier=keyid\n' > ext; openssl x509 -req -in $2.csr -CA $1.pem -CAkey $1-key.pem -set_serial 0x$(openssl rand -hex 16) -days 3650 -extfile ext -out $2.pem 2>/dev/null; }
root rootA; root rootB; leaf rootA sign1; leaf rootA sign2; leaf rootB evil
openssl req -x509 -newkey rsa:2048 -nodes -days 365 -subj "/CN=olddev" -keyout old-key.pem -out old.pem 2>/dev/null
mkdir b; head -c 300000 /dev/urandom > b/system.img; printf '[update]\ncompatible=x\nversion=1\n[bundle]\nformat=verity\n[image.rootfs]\nfilename=system.img\n' > b/manifest.raucm
for s in sign1 sign2 evil old; do $R bundle --cert $s.pem --key $s-key.pem b $s.raucb >/dev/null 2>&1; echo "bundle $s: $?"; done
conf() { printf '[system]\ncompatible=x\nbootloader=noop\nbundle-formats=-plain\n[keyring]\npath=%s\nuse-bundle-signing-time=true\n%s\n[slot.rootfs.0]\ndevice=/dev/null\ntype=raw\n' "$1" "$2" > $3; }
conf /tmp/rootA.pem "" plain.conf
say() { $R -c $1 info $2 >/tmp/o 2>&1 && echo "$1 $2: ACCEPT" || echo "$1 $2: refuse ($(grep -iE 'verif|error|fail' /tmp/o | tail -1 | cut -c1-140))"; }
for b in sign1 sign2 evil old; do say plain.conf $b.raucb; done
echo "== a self-made cert from the signing key must not work"
openssl req -new -key evil-key.pem -subj /CN=sub -out sub.csr; openssl x509 -req -in sub.csr -CA sign1.pem -CAkey sign1-key.pem -set_serial 5 -days 99 -extfile ext -out sub.pem 2>/dev/null
$R bundle --cert sub.pem --key evil-key.pem --intermediate sign1.pem b sub.raucb >/dev/null 2>&1; say plain.conf sub.raucb
echo "== refuse a leaked sign1 with a CRL"
mkdir ca; : > ca/index; echo 01 > ca/crlnumber
printf '[ca]\ndefault_ca=d\n[d]\ndatabase=ca/index\ncrlnumber=ca/crlnumber\ndefault_md=sha384\ndefault_crl_days=10950\n' > ca.conf
openssl ca -config ca.conf -keyfile rootA-key.pem -cert rootA.pem -revoke sign1.pem 2>&1 | tail -1; openssl ca -config ca.conf -keyfile rootA-key.pem -cert rootA.pem -gencrl -out crl.pem 2>&1 | tail -1
cat rootA.pem crl.pem > ringcrl.pem; conf /tmp/ringcrl.pem check-crl=true crl.conf
sleep 1; $R bundle --cert sign2.pem --key sign2-key.pem b later.raucb >/dev/null 2>&1
for b in sign1 sign2 later; do say crl.conf $b.raucb; done
echo "== move a board from the old key: resign"
$R resign --cert old.pem --key old-key.pem --keyring rootA.pem --signing-keyring old.pem sign1.raucb moved.raucb >/tmp/o 2>&1; echo "resign: $? $(tail -1 /tmp/o)"
conf /tmp/old.pem "" old.conf; say old.conf moved.raucb; say old.conf sign1.raucb
wc -l rootA-key.pem | cat
