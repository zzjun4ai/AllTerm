const { Server, utils } = require('ssh2');
const { generateKeyPairSync } = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
async function fixture(options={}) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'allterm-fixture-'));
  fs.mkdirSync(path.join(root,'folder'));fs.writeFileSync(path.join(root,'folder','nested.txt'),'nested');
  fs.writeFileSync(path.join(root,'hello.txt'),'AllTerm SFTP 测试\n');
  const host = generateKeyPairSync('rsa',{modulusLength:2048}).privateKey.export({type:'pkcs1',format:'pem'});
  const identity = generateKeyPairSync('rsa',{modulusLength:2048}).privateKey.export({type:'pkcs1',format:'pem'});
  const publicKey = utils.parseKey(identity).getPublicSSH();
  // Fixed encrypted test identity avoids ssh2 keygen truncating leading zero public bytes.
  const edIdentity={private:fs.readFileSync(path.join(__dirname,'keys','ed25519-encrypted'),'utf8')};
  const edParsedRaw=utils.parseKey(edIdentity.private,'key-passphrase');const edParsed=Array.isArray(edParsedRaw)?edParsedRaw[0]:edParsedRaw;const edPublic=edParsed.getPublicSSH();
  const clients = new Set(), shells = new Set(), sftps = new Set();let connectionsOpened=0,sftpOpened=0;
  const reportStats=()=>{if(options.lifecycleStats)fs.writeFileSync(path.join(root,'lifecycle-stats.json'),JSON.stringify({connections:clients.size,shells:shells.size,connectionsOpened,sftpChannels:sftps.size,sftpHandles:[...sftps].reduce((n,v)=>n+v.handles.size,0),sftpOpened}));};
  const server = new Server({hostKeys:[host]}, client => {
    connectionsOpened++;const sftpFaultClient=connectionsOpened===1;clients.add(client);reportStats(); client.on('error',()=>{}); client.on('close',()=>{clients.delete(client);reportStats();});
    const forwarded=new Map(),sockets=new Set();let firstFactor=false,pendingForwardReply=false;let sessionOpens=0,sftpFaulted=false;
    client.on('close',()=>{for(const server of forwarded.values())server.close();for(const socket of sockets)socket.destroy();});
    client.on('tcpip',(accept,reject,info)=>{if(info.destIP!=='127.0.0.1'&&info.destIP!=='localhost')return reject();const socket=require('node:net').connect({host:info.destIP,port:Number(info.destPort)});sockets.add(socket);let stream;socket.on('connect',()=>{stream=accept();stream.on('error',()=>socket.destroy());stream.on('close',()=>socket.destroy());stream.pipe(socket).pipe(stream);});socket.on('error',()=>{if(stream)stream.destroy();else reject();});socket.on('close',()=>sockets.delete(socket));});
    client.on('request',(accept,reject,name,info)=>{
      if(pendingForwardReply)return;
      if(!info)return accept?.();
      if(info.bindAddr!=='127.0.0.1')return reject?.();
      if(options.rejectForwardRequest===name)return reject?.();
      if(name==='tcpip-forward'){const server=require('node:net').createServer(socket=>{sockets.add(socket);client.forwardOut('127.0.0.1',server.address().port,socket.remoteAddress,socket.remotePort,(e,stream)=>{if(e)return socket.destroy();stream.on('error',()=>socket.destroy());stream.on('close',()=>socket.destroy());socket.on('error',()=>stream.destroy());socket.on('close',()=>{sockets.delete(socket);stream.destroy();});stream.pipe(socket).pipe(stream);});});server.on('error',()=>reject?.());server.listen(info.bindPort,'127.0.0.1',()=>{forwarded.set(server.address().port,server);if(options.stallForwardRequest===name){pendingForwardReply=true;fs.writeFileSync(path.join(root,'stalled-forward.json'),JSON.stringify({port:server.address().port}));return;}accept?.(server.address().port);});}
      else if(name==='cancel-tcpip-forward'){const server=forwarded.get(info.bindPort);if(!server)return reject?.();if(options.stallForwardRequest===name){pendingForwardReply=true;fs.writeFileSync(path.join(root,'stalled-forward.json'),JSON.stringify({port:info.bindPort}));return;}forwarded.delete(info.bindPort);server.close(()=>accept?.());}
      else reject?.();
    });
    client.on('authentication',ctx => {
      if (ctx.username !== 'tester') return ctx.reject();
      if(options.rsaOnly&&ctx.method==='publickey'&&ctx.key.data.equals(edPublic))return ctx.reject(['publickey','password']);
      if(options.keyboardInteractive){
        if(ctx.method==='keyboard-interactive'&&(!options.partialAuth||firstFactor)){
          return ctx.prompt([], 'SSH notice', 'Informational empty round',()=>{
            const prompts=[{prompt:'账户确认：',echo:true},...(!options.partialAuth?[{prompt:'登录密码：',echo:false}]:[])];
            const ask=()=>ctx.prompt(prompts,'SSH MFA','独立 SSH 测试服务',answers=>{
              if(answers[0]!=='tester'||(!options.partialAuth&&answers[1]!=='test-password'))return ctx.reject(['keyboard-interactive']);
              ctx.prompt([{prompt:'验证码：',echo:false}],'OTP','请输入本次验证码',answers=>answers[0]==='246810'?ctx.accept():ctx.reject(['keyboard-interactive']));
            });
            if(options.interactiveNoticeDelayMs)setTimeout(()=>{if(clients.has(client))ask();},options.interactiveNoticeDelayMs).unref();else ask();
          });
        }
        if(options.partialAuth&&ctx.method==='password'&&ctx.password==='test-password'){firstFactor=true;return ctx.reject(['keyboard-interactive'],true);}
        if(options.partialAuth&&ctx.method==='publickey'&&(ctx.key.data.equals(publicKey)||ctx.key.data.equals(edPublic))){
          if(!ctx.signature)return ctx.accept();
          if((ctx.key.data.equals(publicKey)?utils.parseKey(identity):edParsed).verify(ctx.blob,ctx.signature,ctx.hashAlgo)){firstFactor=true;return ctx.reject(['keyboard-interactive'],true);}
        }
        return ctx.reject(options.partialAuth&&!firstFactor?['password','publickey']:['keyboard-interactive']);
      }
      if (ctx.method === 'password' && ctx.password === 'test-password') {
        if(!options.holdPasswordAuth)return ctx.accept();
        fs.writeFileSync(path.join(root,'password-auth-pending'),'ready');
        const resume=()=>{if(!clients.has(client))return;if(fs.existsSync(path.join(root,'password-auth-allow')))return ctx.accept();setTimeout(resume,10).unref();};resume();return;
      }
      if (ctx.method === 'publickey' && (ctx.key.data.equals(publicKey)||ctx.key.data.equals(edPublic))) {
        if (!ctx.signature || (ctx.key.data.equals(publicKey)?utils.parseKey(identity):edParsed).verify(ctx.blob,ctx.signature,ctx.hashAlgo)) return ctx.accept();
      }
      ctx.reject(options.agentFallback?['publickey','password']:undefined);
    });
    client.on('ready',() => client.on('session',(accept,reject) => {
      sessionOpens++;if(options.observeSftp&&sftpFaultClient&&sessionOpens>1)fs.writeFileSync(path.join(root,'sftp-open-count'),String(sessionOpens-1));
      if(options.rejectExtraSftp&&sessionOpens>2)return reject();
      if(options.stallSftpOpen&&sftpFaultClient&&sessionOpens>1){fs.writeFileSync(path.join(root,'sftp-init-pending'),'open');return;}
      if(options.stallSessionOpen){fs.writeFileSync(path.join(root,'session-open-requested'),'ready');client.once('close',()=>fs.writeFileSync(path.join(root,'stalled-client-disconnected'),'closed'));return;}
      const session = accept(); session.on('pty',(accept)=>accept()); session.on('window-change',(accept)=>accept?.());
      if (options.exec) session.on('exec', (accept, reject, info) => {
        const stream = accept();
        stream.write(options.exec(info.command));
        stream.exit(0);
        stream.end();
      });
      session.on('shell',accept => { const stream = accept(); shells.add(stream);reportStats();stream.on('close',()=>{shells.delete(stream);reportStats();});stream.write('fixture ready\r\n'); stream.on('data',data => {if(options.closeOnInput&&data.toString().includes(options.closeOnInput))client.end();else stream.write(data);}); if(options.pauseShellInput){stream.pause();stream.once('readable',()=>fs.writeFileSync(path.join(root,'shell-input-buffered'),'ready'));} });
      if(sftpFaultClient&&sessionOpens>1&&(options.stallSftpHandshakeAlways||(!sftpFaulted&&(options.stallSftpHandshakeOnce||options.rejectSftpOnce)))){
        sftpFaulted=true;
        session.on('subsystem',(accept,reject,info)=>{
          if(info.name!=='sftp')return reject?.();
          if(options.rejectSftpOnce){fs.writeFileSync(path.join(root,'sftp-init-pending'),'reject');return reject?.();}
          const stream=accept();stream.on('error',()=>{});stream.on('data',()=>fs.writeFileSync(path.join(root,'sftp-init-pending'),'version'));
          stream.on('close',()=>fs.writeFileSync(path.join(root,'sftp-init-channel-closed'),'closed'));
        });return;
      }
      session.on('sftp',accept => {
        const s = accept(), handles = new Map(); let next = 0;
        const record={stream:s,handles};sftps.add(record);sftpOpened++;reportStats();
        const local = remote => { const target = path.resolve(root,'.'+('/'+remote).replaceAll('\\','/')); if (target !== root && !target.startsWith(root+path.sep)) throw Error('outside fixture'); return target; };
        let directoryDelayed=false;
        const directoryReply=(kind,dir,reply)=>{
          if(options.delayDirectory===kind&&dir===local('/blocked-dir')&&!directoryDelayed){
            directoryDelayed=true;fs.writeFileSync(path.join(root,'directory-pending'),'ready');
            setTimeout(()=>{if(s.destroyed||!sftps.has(record)){fs.writeFileSync(path.join(root,'directory-late-dropped'),'closed');return;}reply();fs.writeFileSync(path.join(root,'directory-replied'),'sent');},2500);
          }else reply();
        };
        const result = (req,e) => s.status(req,e ? e.code === 'ENOENT' ? 2 : 4 : 0);
        const handle = (req,value) => { const h = Buffer.alloc(4);h.writeUInt32BE(++next);handles.set(next,value);reportStats();if(typeof value==='object')directoryReply('OPENDIR',value.dir,()=>s.handle(req,h));else s.handle(req,h); };
        const attrs = stat => ({mode:stat.mode,uid:0,gid:0,size:stat.size,atime:Math.floor(stat.atimeMs/1000),mtime:Math.floor(stat.mtimeMs/1000)});
        let metadataDelayed=false,metadataCount=0;
        const metadata=(kind,req,read)=>{
          const delayed=options.delayMetadata===kind&&!metadataDelayed&&metadataCount++===(options.delayMetadataAfter||0);
          const run=()=>{if(s.destroyed)return;read((e,stat)=>{if(e)result(req,e);else s.attrs(req,{...attrs(stat),...(kind==='FSTAT'&&options.reportedFileSize!==undefined?{size:options.reportedFileSize}:{})});if(delayed)fs.writeFileSync(path.join(root,'metadata-replied'),'sent');});};
          if(delayed){metadataDelayed=true;fs.writeFileSync(path.join(root,'metadata-pending'),'ready');setTimeout(run,2500);}else run();
        };
        s.on('close',()=>{for(const value of handles.values())if(typeof value==='number')fs.close(value,()=>{});handles.clear();sftps.delete(record);reportStats();});
        s.on('OPENDIR',(req,remote) => {try {handle(req,{dir:local(remote),names:null,offset:0});}catch(e){result(req,e);}});
        s.on('READDIR',(req,h) => {try{const item=handles.get(h.readUInt32BE());if(!item)return s.status(req,4);if(!item.names){item.names=fs.readdirSync(item.dir);if(options.caseAliasDirectories&&item.dir===path.join(root,'collision'))item.names.push('a');}if(item.offset>=item.names.length)return s.status(req,1);const batch=item.names.slice(item.offset,item.offset+100);item.offset+=batch.length;directoryReply('READDIR',item.dir,()=>s.name(req,batch.map(name=>({filename:name,longname:name,attrs:attrs(fs.lstatSync(path.join(item.dir,name)))}))));}catch(e){result(req,e);}});
        s.on('STAT',(req,remote) => {if(options.delayMetadata&&remote.includes('.allterm-'))fs.writeFileSync(path.join(root,'temporary-stat'),'seen');try {metadata('STAT',req,cb=>fs.stat(local(remote),cb));}catch(e){result(req,e);}});
        s.on('LSTAT',(req,remote) => {try {metadata('LSTAT',req,cb=>fs.lstat(local(remote),cb));}catch(e){result(req,e);}});
        s.on('FSTAT',(req,h)=>{const fd=handles.get(h.readUInt32BE());metadata('FSTAT',req,cb=>fs.fstat(fd,cb));});
        s.on('OPEN',(req,remote,flags) => {try{fs.open(local(remote),utils.sftp.flagsToString(flags),(e,fd)=>e?result(req,e):handle(req,fd));}catch(e){result(req,e);}});
        s.on('READ',(req,h,offset,length) => {const read=()=>{if(s.destroyed)return;const fd=handles.get(h.readUInt32BE());if(typeof fd!=='number')return s.status(req,4);const buffer=Buffer.alloc(length);fs.read(fd,buffer,0,length,offset,(e,n)=>e?result(req,e):n?s.data(req,buffer.subarray(0,n)):s.status(req,1));};if(options.readDelayMs)setTimeout(read,options.readDelayMs);else read();});
        s.on('WRITE',(req,h,offset,data) => {const write=()=>{if(s.destroyed)return;const fd=handles.get(h.readUInt32BE());if(typeof fd!=='number')return s.status(req,4);if(options.disconnectAfterBytes&&offset>=options.disconnectAfterBytes){client.end();return;}fs.write(fd,data,0,data.length,offset,e=>result(req,e));};if(options.writeDelayMs)setTimeout(write,options.writeDelayMs);else write();});
        s.on('MKDIR',(req,remote)=>{try{fs.mkdir(local(remote),e=>result(req,e));}catch(e){result(req,e);}});
        s.on('RMDIR',(req,remote)=>{try{fs.rmdir(local(remote),e=>result(req,e));}catch(e){result(req,e);}});
        s.on('REMOVE',(req,remote)=>{try{fs.unlink(local(remote),e=>result(req,e));}catch(e){result(req,e);}});
        s.on('RENAME',(req,from,to)=>{try{fs.rename(local(from),local(to),e=>result(req,e));}catch(e){result(req,e);}});
        s.on('SETSTAT',(req,remote,attrs)=>{try{
          const reply=e=>{if(options.delaySetstat&&remote.includes('.allterm-')&&!e){fs.writeFileSync(path.join(root,'setstat-pending'),'ready');setTimeout(()=>{if(!s.destroyed){result(req,e);fs.writeFileSync(path.join(root,'setstat-replied'),'sent');}},2500);}else result(req,e);};
          if(attrs.mode!==undefined)fs.chmod(local(remote),attrs.mode,reply);else reply();
        }catch(e){result(req,e);}});
        s.on('CLOSE',(req,h) => {const id=h.readUInt32BE(),item=handles.get(id);handles.delete(id);reportStats();if(typeof item==='number')fs.close(item,e=>result(req,e));else directoryReply('CLOSE',item?.dir,()=>s.status(req,0));});
      });
    }));
  });
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));reportStats();
  const slowKeyServers=[],slowKeySockets=new Set(),slowKeyTimers=new Set(),slowKeyPaths=[];
  if(options.slowKeyFile&&process.platform==='win32')for(let index=0;index<2;index++){
    const pipe='\\\\.\\pipe\\allterm-key-'+require('node:crypto').randomUUID();slowKeyPaths.push(pipe);
    const keyServer=require('node:net').createServer(socket=>{
      slowKeySockets.add(socket);socket.on('error',()=>{});socket.on('close',()=>slowKeySockets.delete(socket));
      fs.writeFileSync(path.join(root,`key-read-${index}-pending`),'ready');
      const timer=setTimeout(()=>{slowKeyTimers.delete(timer);socket.end(identity,()=>fs.writeFileSync(path.join(root,`key-read-${index}-replied`),'sent'));},2500);slowKeyTimers.add(timer);
    });slowKeyServers.push(keyServer);await new Promise(resolve=>keyServer.listen(pipe,resolve));
  }
  const keyPath=path.join(root,'id_rsa');fs.writeFileSync(keyPath,identity);const edKeyPath=path.join(root,'id_ed25519');fs.writeFileSync(edKeyPath,edIdentity.private);
  return {get connectionsOpened(){return connectionsOpened;},get activeConnections(){return clients.size;},get activeShells(){return Array.from(shells);},root,keyPath,edKeyPath,slowKeyPaths,fingerprint:'SHA256:'+require('node:crypto').createHash('sha256').update(utils.parseKey(host).getPublicSSH()).digest('base64').replace(/=+$/, ''),port:server.address().port,close:async()=>{for(const timer of slowKeyTimers)clearTimeout(timer);for(const socket of slowKeySockets)socket.destroy();await Promise.all(slowKeyServers.map(server=>new Promise(resolve=>server.close(resolve))));for(const client of clients)client.end();await new Promise(resolve=>server.close(resolve));if(path.dirname(root)!==os.tmpdir() || !path.basename(root).startsWith('allterm-fixture-'))throw Error('unexpected cleanup path');fs.rmSync(root,{recursive:true,force:true});}};
}
module.exports={fixture};




