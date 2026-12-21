const test=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {utils}=require('ssh2');
test('fixed encrypted Ed25519 fixture matches its public key and verifies signatures',()=>{
 const identity=fs.readFileSync(path.join(__dirname,'keys','ed25519-encrypted'),'utf8');
 const expected=Buffer.from(fs.readFileSync(path.join(__dirname,'keys','ed25519-encrypted.pub'),'utf8').trim().split(/\s+/)[1],'base64');
 const parsed=utils.parseKey(identity,'key-passphrase');
 assert.equal(typeof parsed.getPublicSSH,'function',parsed.message);
 assert.deepEqual(parsed.getPublicSSH(),expected);
 assert.equal(expected.readUInt32BE(15),32);
 const data=Buffer.from('AllTerm isolated fixture signature');
 const signature=parsed.sign(data);assert.ok(Buffer.isBuffer(signature));assert.equal(parsed.verify(data,signature),true);
 assert.ok(utils.parseKey(identity,'wrong-passphrase') instanceof Error);
 const wire=Buffer.from(identity.split(/\r?\n/).filter(line=>!line.startsWith('-----')).join(''),'base64');
 assert.equal(wire.subarray(19,19+wire.readUInt32BE(15)).toString(),'aes256-cbc');
});
