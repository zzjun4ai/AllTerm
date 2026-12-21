const http = require('node:http');
async function davFixture() {
  const state={body:null,etag:'"1"',fail:false,collection:false,requests:[]};
  const server=http.createServer(async(req,res)=>{
    state.requests.push({method:req.method,url:req.url});
    if(req.headers.authorization!=='Basic '+Buffer.from('dav-user:dav-password').toString('base64')){res.writeHead(401);res.end();return;}
    if(req.url==='/redirect/AllTerm/allterm-config.json'){res.writeHead(302,{Location:'/trap'});res.end();return;}
    if(req.url==='/dav/AllTerm/'){
      if(req.method==='MKCOL'){if(state.mkcolStatus){res.writeHead(state.mkcolStatus);res.end();return;}res.writeHead(state.collection?405:201);state.collection=true;res.end();return;}
      if(req.method==='PROPFIND'){res.writeHead(state.collection?207:404,{'Content-Type':'application/xml'});res.end('<d:multistatus xmlns:d="DAV:"/>');return;}
    }
    if(req.url!=='/dav/AllTerm/allterm-config.json'||!state.collection){res.writeHead(404);res.end();return;}
    if(state.fail){res.writeHead(500);res.end();return;}
    if(req.method==='HEAD'){res.writeHead(state.body===null?404:200,{ETag:state.etag});res.end();return;}
    if(req.method==='GET'){res.writeHead(state.body===null?404:200,{'Content-Type':'application/json',ETag:state.etag});res.end(state.body);return;}
    if(req.method==='PUT'){
      if((req.headers['if-none-match']==='*'&&state.body!==null)||(req.headers['if-match']&&req.headers['if-match']!==state.etag)){res.writeHead(412);res.end();return;}
      const chunks=[];for await(const chunk of req)chunks.push(chunk);state.body=Buffer.concat(chunks).toString();state.etag='"'+(Number(state.etag.replaceAll('"',''))+1)+'"';res.writeHead(201,{ETag:state.etag});res.end();return;
    }
    res.writeHead(405);res.end();
  });
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  return {state,url:`http://127.0.0.1:${server.address().port}/dav/`,close:()=>new Promise(resolve=>{server.close(resolve);server.closeAllConnections();})};
}
module.exports={davFixture};
