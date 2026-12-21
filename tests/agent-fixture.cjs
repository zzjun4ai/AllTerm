const net=require('node:net'),crypto=require('node:crypto'),os=require('node:os'),path=require('node:path'),{utils}=require('ssh2');
const uint=n=>{const b=Buffer.alloc(4);b.writeUInt32BE(n);return b;};
const string=b=>{b=Buffer.isBuffer(b)?b:Buffer.from(b);return Buffer.concat([uint(b.length),b]);};
async function agentFixture(privateKeys){
 const keys=[utils.parseKey(crypto.generateKeyPairSync('rsa',{modulusLength:2048}).privateKey.export({type:'pkcs1',format:'pem'})),...privateKeys.map(key=>typeof key.getPublicSSH==='function'?key:utils.parseKey(key))];
 const endpoint=process.platform==='win32'?String.raw`\\.\pipe\allterm-agent-${process.pid}-${crypto.randomUUID()}`:path.join(os.tmpdir(),`allterm-agent-${crypto.randomUUID()}.sock`);
 const live=new Set(),state={mode:'normal',connections:0,identityRequests:0,signs:[],protocolErrors:[]};
 const server=net.createServer(socket=>{
  live.add(socket);state.connections++;let pending=Buffer.alloc(0);socket.on('error',()=>{});socket.on('close',()=>live.delete(socket));
  const reply=body=>socket.write(Buffer.concat([uint(body.length),body]));
  socket.on('data',data=>{pending=Buffer.concat([pending,data]);while(pending.length>=4){
   const length=pending.readUInt32BE();if(length>262144){state.protocolErrors.push('oversized client frame');socket.destroy();return;}if(pending.length<4+length)return;
   const frame=pending.subarray(4,4+length);pending=pending.subarray(4+length);let offset=1;
   const read=()=>{if(offset+4>frame.length)throw Error('truncated string');const len=frame.readUInt32BE(offset);offset+=4;if(offset+len>frame.length)throw Error('truncated payload');const b=frame.subarray(offset,offset+len);offset+=len;return b;};
   try{
    if(frame[0]===11){state.identityRequests++;const available=state.mode==='empty'?[]:keys;reply(Buffer.concat([Buffer.from([12]),uint(available.length),...available.flatMap((key,i)=>[string(key.getPublicSSH()),string('fixture-'+i)])]));}
    else if(frame[0]===13){const key=read(),data=read();if(offset+4!==frame.length)throw Error('invalid sign flags');const flags=frame.readUInt32BE(offset),identity=keys.find(k=>k.getPublicSSH().equals(key));if(!identity){reply(Buffer.from([5]));continue;}
     const ed=identity.type==='ssh-ed25519',algorithm=ed?'ssh-ed25519':flags&4?'rsa-sha2-512':flags&2?'rsa-sha2-256':'ssh-rsa',hash=ed?undefined:flags&4?'sha512':flags&2?'sha256':'sha1';state.signs.push({algorithm,flags});
     if(state.mode==='hold')continue;if(state.mode==='refuse'){reply(Buffer.from([5]));continue;}if(state.mode==='oversized'){socket.write(uint(262145));continue;}
     const signature=identity.sign(data,hash);if(signature instanceof Error)throw signature;reply(Buffer.concat([Buffer.from([14]),string(Buffer.concat([string(algorithm),string(signature)]))]));
    }else reply(Buffer.from([5]));
   }catch(error){state.protocolErrors.push(error.message);socket.destroy();}
  }});
 });
 await new Promise((resolve,reject)=>{server.once('error',reject);server.listen(endpoint,resolve);});
 return {endpoint,live,state,close:async()=>{for(const socket of live)socket.destroy();await new Promise(r=>server.close(r));}};
}
module.exports={agentFixture};
