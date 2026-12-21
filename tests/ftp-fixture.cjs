// Independent local FTP/explicit-FTPS wire fixture. Certificates and credentials are public test-only data.
const net=require('node:net'),tls=require('node:tls'),fs=require('node:fs'),fsp=require('node:fs/promises'),path=require('node:path'),os=require('node:os');
const {pipeline}=require('node:stream/promises'),{Transform}=require('node:stream');
async function ftpFixture(options={}){
 const root=await fsp.mkdtemp(path.join(os.tmpdir(),'allterm-ftp-fixture-'));await fsp.mkdir(path.join(root,'folder'));await fsp.writeFile(path.join(root,'hello.txt'),'FTP 中文内容\n');await fsp.writeFile(path.join(root,'folder','nested.txt'),'nested');
 const caPath=path.join(__dirname,'certs','ftp-ca.pem'),secureContext=tls.createSecureContext({key:fs.readFileSync(path.join(__dirname,'certs','ftp-server-key.pem')),cert:fs.readFileSync(path.join(__dirname,'certs','ftp-server.pem'))});
 const controls=new Set(),dataSockets=new Set(),listeners=new Set(),state={commands:[],encryptedData:0,connections:0,get activeConnections(){return controls.size;},get activeDataConnections(){return dataSockets.size;}};
 const server=net.createServer(initial=>{
  initial.setNoDelay(true);state.connections++;let socket=initial,encrypted=false,protectedData=false,authenticated=false,user='',cwd='/',renameFrom='',abortRequested=false,stored=false,commitDelayed=false,pending='',decoder=new (require('node:string_decoder').StringDecoder)('utf8'),chain=Promise.resolve(),passive=null;
  const send=line=>{if(!socket.destroyed)socket.write(line+'\r\n');};
  const local=remote=>{const virtual=path.posix.resolve(cwd,remote||'.');const result=path.resolve(root,'.'+virtual);if(result!==root&&!result.startsWith(root+path.sep))throw Error('outside fixture');return result;};
  const fact=(name,stat)=>`type=${stat.isSymbolicLink()?'link':stat.isDirectory()?'dir':'file'};size=${options.reportedFileSize??stat.size};modify=${stat.mtime.toISOString().replace(/\D/g,'').slice(0,14)}; ${name}`;
  const prepare=async extended=>{if(passive){passive.server.close();listeners.delete(passive.server);}let resolve;const ready=new Promise(r=>resolve=r);const listener=net.createServer(raw=>{listener.close();listeners.delete(listener);dataSockets.add(raw);raw.on('error',()=>{});raw.on('close',()=>dataSockets.delete(raw));if(protectedData){const secure=new tls.TLSSocket(raw,{isServer:true,secureContext});dataSockets.add(secure);secure.on('error',()=>{});secure.on('close',()=>dataSockets.delete(secure));secure.once('secure',()=>{state.encryptedData++;resolve(secure);});}else resolve(raw);});listeners.add(listener);await new Promise(r=>listener.listen(0,'127.0.0.1',r));passive={server:listener,ready};const port=listener.address().port;send(extended?`229 Entering Extended Passive Mode (|||${port}|)`:`227 Entering Passive Mode (127,0,0,1,${port>>8},${port&255})`);};
  const data=async(command,arg)=>{if(!passive){send('425 Use EPSV first');return;}const active=passive;passive=null;send('150 Opening data connection');const stream=await active.ready;
   try{const target=local(arg);if(command==='MLSD'||command==='LIST'){const names=await fsp.readdir(target);const lines=[];for(const name of names){const stat=await fsp.lstat(path.join(target,name));lines.push(command==='MLSD'?fact(name,stat):`${stat.isDirectory()?'d':'-'}rw-r--r-- 1 ftp ftp ${stat.size} Nov 27 2026 ${name}`);}await new Promise((resolve,reject)=>{stream.once('error',reject);stream.end(lines.join('\r\n')+'\r\n',resolve);});}
   else if(command==='RETR'){const length=options.truncateDownloadBytes;const source=fs.createReadStream(target,length?{end:length-1}:{});if(options.readDelayMs){const delay=new Transform({transform(chunk,encoding,done){setTimeout(()=>done(null,chunk),options.readDelayMs);}});await pipeline(source,delay,stream);}else await pipeline(source,stream);}
   else{const targetFile=fs.createWriteStream(target);if(options.writeDelayMs){const delay=new Transform({transform(chunk,encoding,done){setTimeout(()=>done(null,chunk),options.writeDelayMs);}});await pipeline(stream,delay,targetFile);}else await pipeline(stream,targetFile);}
   send(abortRequested?'426 Transfer aborted':'226 Transfer complete');
   }catch(e){stream.destroy();send('426 Transfer aborted');}
  };
  const handle=async line=>{const space=line.indexOf(' '),command=(space<0?line:line.slice(0,space)).toUpperCase(),arg=space<0?'':line.slice(space+1);state.commands.push({command,secure:encrypted,arg:command==='PASS'?'[test password]':arg});
   if(command==='AUTH'){if(arg.toUpperCase()!=='TLS'){send('504 TLS only');return;}socket.removeListener('data',receive);send('234 Begin TLS');const secure=new tls.TLSSocket(socket,{isServer:true,secureContext});encrypted=true;socket=secure;attach(secure);return;}
   if(command==='USER'){if(options.requireTls&&!encrypted){send('534 TLS required');return;}user=arg;send('331 Password required');return;}
   if(command==='PASS'){authenticated=user==='tester'&&arg==='test-password';send(authenticated?'230 Logged in':'530 Login incorrect');return;}
   if(command==='PBSZ'){send('200 PBSZ OK');return;}if(command==='PROT'){protectedData=arg==='P';send(protectedData?'200 Private data':'536 Private required');return;}
   if(!authenticated){send('530 Login first');return;}
   if(command==='FEAT'){send('211-Features');send(' MLST type*;size*;modify*;');send(' UTF8');send(' EPSV');send('211 End');return;}
   if(['TYPE','OPTS','NOOP'].includes(command)){send('200 OK');return;}if(command==='SYST'){send('215 UNIX Type: L8');return;}
   if(command==='PWD'){send(`257 "${cwd}"`);return;}if(command==='CWD'){const stat=await fsp.stat(local(arg));if(!stat.isDirectory())throw Error('not directory');cwd=path.posix.resolve(cwd,arg);send('250 Directory changed');return;}
   if(command==='EPSV'){if(options.noEpsv){send('502 EPSV unsupported');return;}await prepare(true);return;}if(command==='PASV'){await prepare(false);return;}
   if(command==='MLST'){if(options.noMlst){send('502 MLST unsupported');return;}if(options.delayCommitMetadata&&stored&&!commitDelayed&&arg==='/protected.bin'){commitDelayed=true;await fsp.writeFile(path.join(root,'commit-pending'),'ready');await new Promise(resolve=>setTimeout(resolve,2500));await fsp.writeFile(path.join(root,'commit-replied'),'sent');}const stat=await fsp.lstat(local(arg));send('250-File info');send(' '+fact(arg,stat));send('250 End');return;}
   if(command==='MLSD'&&options.noMlsd){send('502 MLSD unsupported');return;}
   if(['MLSD','LIST','RETR','STOR'].includes(command)){if(command==='STOR')stored=true;await data(command,arg);return;}
   if(command==='SIZE'){send('213 '+(await fsp.stat(local(arg))).size);return;}if(command==='MKD'){await fsp.mkdir(local(arg));send('257 Created');return;}if(command==='RMD'){await fsp.rmdir(local(arg));send('250 Removed');return;}if(command==='DELE'){await fsp.unlink(local(arg));send('250 Deleted');return;}
   if(command==='RNFR'){await fsp.lstat(local(arg));renameFrom=arg;send('350 Rename ready');return;}
   if(command==='RNTO'){if(options.failCommitRename&&renameFrom.includes('.allterm-')&&renameFrom.endsWith('.tmp')){send('550 Commit intentionally rejected');return;}await fsp.rename(local(renameFrom),local(arg));renameFrom='';send('250 Renamed');return;}
   if(command==='ABOR'){abortRequested=false;send('226 Abort complete');return;}
   if(command==='QUIT'){send('221 Bye');socket.end();return;}send('502 Unsupported');
  };
  function receive(bytes){pending+=decoder.write(bytes);let end;while((end=pending.indexOf('\r\n'))>=0){const line=pending.slice(0,end);pending=pending.slice(end+2);if(line.toUpperCase()==='ABOR')abortRequested=true;chain=chain.then(()=>handle(line)).catch(()=>send('550 Unavailable'));}}
  function attach(s){controls.add(s);s.on('error',()=>{});s.on('data',receive);s.on('close',()=>{controls.delete(s);if(passive){passive.server.close();listeners.delete(passive.server);}});}
  attach(socket);send('220 AllTerm FTP test fixture');
 });await new Promise(r=>server.listen(0,'127.0.0.1',r));
 return {root,port:server.address().port,caPath,state,async close(){for(const s of controls)s.destroy();for(const s of dataSockets)s.destroy();for(const s of listeners)s.close();await new Promise(r=>server.close(r));if(path.dirname(root)!==os.tmpdir()||!path.basename(root).startsWith('allterm-ftp-fixture-'))throw Error('bad cleanup path');await fsp.rm(root,{recursive:true,force:true,maxRetries:10,retryDelay:100});}};
}
module.exports={ftpFixture};
