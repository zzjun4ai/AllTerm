// Local-only UI acceptance service. GPU commands are recorded, never executed.
const fs = require('node:fs');
const path = require('node:path');
const { fixture } = require('./fixture.cjs');
const { davFixture } = require('./dav-fixture.cjs');
const root = path.resolve(process.argv[2]);
fs.mkdirSync(root, { recursive: true });
const sample = '==CPU1==\ncpu 100 0 0 100 0 0 0 0\n==CPU2==\ncpu 120 0 0 180 0 0 0 0\n==MEM==\nMemTotal: 67108864 kB\nMemAvailable: 50331648 kB\n==UPTIME==\n100 1\n==GPU==\n0, GPU-aa, Acceptance GPU 0, 0, 0, 24576, 30, 10\n2, GPU-bb, Acceptance GPU 2, 0, 0, 24576, 30, 10\n5, GPU-cc, Acceptance GPU 5, 0, 0, 24576, 30, 10\n==END==';
(async () => {
  const commands = [];
  const ssh = await fixture({ exec(command) {
    if (command.includes('==CPU1==')) return sample;
    const match = command.match(/allterm_gpu_(mem|burn)_(\d+)\.pid/);
    commands.push(match ? { mode: match[1], gpu: Number(match[2]) } : { operation: 'status-or-stop' });
    fs.writeFileSync(path.join(root, 'gpu-commands.json'), JSON.stringify(commands, null, 2));
    return match ? `Local acceptance fixture: recorded GPU #${match[2]}\n` : 'Local acceptance fixture: no workloads executed\n';
  }});
  const dav = await davFixture();
  const timer = setInterval(() => {
    fs.writeFileSync(path.join(root, 'dav-state.json'), JSON.stringify(dav.state, null, 2));
    const control = path.join(root, 'dav-control.json');
    if (fs.existsSync(control)) {
      const data = JSON.parse(fs.readFileSync(control));
      if (data.body !== undefined) dav.state.body = data.body;
      fs.renameSync(control, path.join(root, 'dav-control-applied.json'));
    }
  }, 250);
  const info = { port: ssh.port, fingerprint: ssh.fingerprint, davUrl: dav.url };
  fs.writeFileSync(path.join(root, 'fixture.json'), JSON.stringify(info, null, 2));
  if (process.argv[3]) {
    const template = JSON.parse(fs.readFileSync(process.argv[3], 'utf8'));
    template.profiles[0].port = ssh.port;
    template.hosts = { [`127.0.0.1:${ssh.port}`]: ssh.fingerprint };
    template.webdav.url = dav.url;
    const appdata = path.join(root, 'appdata');
    const legacy = path.join(appdata, 'com.allterm.desktop');
    fs.mkdirSync(legacy, { recursive: true });
    fs.writeFileSync(path.join(legacy, 'connections.json'), JSON.stringify(template, null, 2));
    fs.copyFileSync(path.join(legacy, 'connections.json'), path.join(legacy, 'connections.before-webdav.json'));
    const env = { ...process.env, APPDATA: appdata, NO_PROXY: '127.0.0.1,localhost' };
    delete env.ALLTERM_DATA_DIR;
    const app = require('node:child_process').spawn(path.resolve(process.env.ALLTERM_ACCEPTANCE_EXE || 'release/AllTerm-0.3.0.exe'), [], {
      env, stdio: ['ignore', 'ignore', 'pipe'],
    });
    app.stderr.pipe(fs.createWriteStream(path.join(root, 'app-stderr.log')));
    app.on('exit', code => console.log(`Application exited: ${code}`));
  }
  console.log(JSON.stringify(info));
  process.stdin.once('data', async () => {
    clearInterval(timer);
    await dav.close();
    await ssh.close();
    process.exit();
  });
})().catch(error => { console.error(error); process.exit(1); });
