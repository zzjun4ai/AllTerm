const {ftpFixture}=require('./ftp-fixture.cjs');
(async()=>{const f=await ftpFixture(process.argv[2]?JSON.parse(process.argv[2]):{});process.stdout.write(JSON.stringify({root:f.root,port:f.port,caPath:f.caPath})+'\n');process.stdin.once('data',async()=>{await f.close();process.exit();});})().catch(e=>{console.error(e);process.exit(1);});
