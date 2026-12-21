// Loopback-only RFB 3.8 fixture: no authentication, two-by-two raw framebuffer.
const net=require('node:net'),crypto=require('node:crypto');
async function vncFixture({password}={}){
 const sockets=new Set(),state={connections:0,initialized:0,frameRequests:0,framesSent:0,keys:[],pointers:[],clipboard:[],authRejected:0,errors:[]};
 const server=net.createServer(socket=>{
  sockets.add(socket);state.connections++;socket.on('error',()=>{});socket.on('close',()=>sockets.delete(socket));let pending=Buffer.alloc(0),stage='version',bpp=32,shifts=[16,8,0],bigEndian=false,sent=false;
  socket.write('RFB 003.008\n');
  socket.on('data',chunk=>{pending=Buffer.concat([pending,chunk]);try{while(pending.length){
   let size=0;
   if(stage==='version'){size=12;if(pending.length<size)return;if(pending.subarray(0,12).toString()!=='RFB 003.008\n')throw Error('unexpected RFB version');socket.write(Buffer.from([1,password?2:1]));stage='security';}
   else if(stage==='security'){size=1;if(pending[0]!== (password?2:1))throw Error('unexpected security choice');if(password){socket.write(Buffer.alloc(16,42));stage='auth';}else{socket.write(Buffer.alloc(4));stage='shared';}}
   else if(stage==='auth'){size=16;if(pending.length<size)return;const key=Buffer.alloc(8);Buffer.from(password).copy(key,0,0,8);for(let i=0;i<8;i++){let v=key[i],reversed=0;for(let b=0;b<8;b++){reversed=(reversed<<1)|(v&1);v>>=1;}key[i]=reversed;}const cipher=crypto.createCipheriv('des-ede3',Buffer.concat([key,key,key]),null);cipher.setAutoPadding(false);const expected=Buffer.concat([cipher.update(Buffer.alloc(16,42)),cipher.final()]);if(!pending.subarray(0,16).equals(expected)){state.authRejected++;socket.end(Buffer.from([0,0,0,1,0,0,0,0]));return;}socket.write(Buffer.alloc(4));stage='shared';}
   else if(stage==='shared'){size=1;const name=Buffer.from('AllTerm VNC test');const init=Buffer.alloc(24);init.writeUInt16BE(2,0);init.writeUInt16BE(2,2);init[4]=32;init[5]=24;init[7]=1;for(const offset of [8,10,12])init.writeUInt16BE(255,offset);init[14]=16;init[15]=8;init.writeUInt32BE(name.length,20);socket.write(Buffer.concat([init,name]));stage='messages';state.initialized++;}
   else{
    const type=pending[0];if(type===0)size=20;else if(type===2){if(pending.length<4)return;size=4+pending.readUInt16BE(2)*4;}else if(type===3)size=10;else if(type===4)size=8;else if(type===5)size=6;else if(type===6){if(pending.length<8)return;size=8+pending.readUInt32BE(4);}else throw Error('unsupported test client message '+type);
    if(size>1048576)throw Error('test message too large');if(pending.length<size)return;
    if(type===0){bpp=pending[4];bigEndian=!!pending[6];shifts=[pending[14],pending[15],pending[16]];if(![8,16,32].includes(bpp))throw Error('invalid pixel format');}
    if(type===4)state.keys.push({down:!!pending[1],key:pending.readUInt32BE(4)});if(type===5)state.pointers.push({mask:pending[1],x:pending.readUInt16BE(2),y:pending.readUInt16BE(4)});if(type===6)state.clipboard.push(pending.subarray(8,size).toString());
    if(type===3){state.frameRequests++;if(sent){pending=pending.subarray(size);continue;}const frame=Buffer.alloc(16+4*bpp/8);frame.writeUInt16BE(1,2);frame.writeUInt16BE(2,8);frame.writeUInt16BE(2,10);for(let i=0;i<4;i++){const rgb=[[255,0,0],[0,255,0],[0,0,255],[255,255,255]][i];const value=rgb.reduce((v,c,k)=>v+(c<<shifts[k]),0)>>>0;if(bpp===32){bigEndian?frame.writeUInt32BE(value,16+i*4):frame.writeUInt32LE(value,16+i*4);} }socket.write(frame);const clip=Buffer.from('VNC fixture clipboard'),header=Buffer.alloc(8);header[0]=3;header.writeUInt32BE(clip.length,4);socket.write(Buffer.concat([header,clip]));sent=true;state.framesSent++;}
   }
   pending=pending.subarray(size);
  }}catch(error){state.errors.push(error.message);socket.destroy();}});
 });await new Promise(r=>server.listen(0,'127.0.0.1',r));
 return {port:server.address().port,state,get active(){return sockets.size;},async close(){for(const s of sockets)s.destroy();await new Promise(r=>server.close(r));}};
}
module.exports={vncFixture};
