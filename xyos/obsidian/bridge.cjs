'use strict';

// No Obsidian imports here. A real Windows client can exercise this transport against synthetic rows.
const fs = require('node:fs');
const net = require('node:net');
const path = require('node:path');
const {randomBytes, createHmac} = require('node:crypto');

function requireState(ok) {
    if (!ok) throw Error('Unavailable or stale');
}
const endpointName = 'xyos-v1.endpoint';
const pipe = secret => '\\\\.\\pipe\\smooth-xyos-' + secret.slice(0, 32);
const identifier = /^[a-f0-9]{32}$/;
const operations = new Set(['read', 'desk', 'draft', 'compose', 'plan', 'detail', 'start', 'pause', 'finish']);

function parse(line, token) {
    const obj = JSON.parse(line);
    requireState(obj?.v === 1 && obj.auth === token && operations.has(obj.op));
    const {op, key, text, local} = obj;
    const keys = ['auth', 'v', 'op'];
    if (op==='plan') {
        // Dialog seeds only. A source task id may only come from the trusted completion dialog.
        const {origin,date,time,kind}=obj;
        requireState(['quick','import','notice'].includes(origin) && ['todo','event'].includes(kind));
        requireState(typeof text==='string' && text.trim() && text.length<=500 && !/[\u0000-\u001f\u007f]/.test(text));
        requireState(typeof date==='string' && /^\d{4}-\d\d-\d\d$/.test(date) && Number.isFinite(Date.parse(date)) &&
            new Date(date+'T00:00:00Z').toISOString().slice(0,10)===date);
        requireState(typeof time==='string' && (time==='' || kind==='event' && minutes(time)>=0));
        requireState(Object.keys(obj).every(k=>[...keys,'text','origin','date','time','kind'].includes(k)));
        return {op,text,origin,date,time,kind};
    }
    if (op === 'read') {
        if(local===true) keys.push('local');
        if(obj.on!==undefined){
            requireState(typeof obj.on==='string' && /^\d{4}-\d\d-\d\d$/.test(obj.on) &&
                Number.isFinite(Date.parse(obj.on)) && new Date(obj.on).toISOString().slice(0,10)===obj.on);
            keys.push('on');
        }
    } else if (op==='compose') {
        requireState(typeof text==='string' && text.trim() && text.length<=500 && !/[\r\n\0]/.test(text));
        requireState(typeof obj.excerpt==='string' && obj.excerpt.length<=2400 && !obj.excerpt.includes('\0'));
        requireState(typeof obj.received==='string' && /^\d{4}-\d\d-\d\d$/.test(obj.received));
        keys.push('text','excerpt','received');
    } else if (op === 'draft') {
        requireState(typeof text === 'string' && text.trim() && !text.includes('\0') && Buffer.byteLength(text) <= 8192);
        keys.push('text');
    } else if (!['read', 'desk'].includes(op)) {
        requireState(typeof key === 'string' && identifier.test(key));
        keys.push('key');
    }
    requireState(Object.keys(obj).every(k => keys.includes(k)));
    return op==='compose'?{op,text,excerpt:obj.excerpt,received:obj.received}:{op, key, text, local,...(obj.on?{on:obj.on}:{})};
}

// An already listening companion in another vault must never be silently replaced.
async function inUse(old) {
    requireState(/^[a-f0-9]{96}$/.test(old));
    return new Promise(resolve => {
        const c = net.connect(pipe(old));
        const done = busy => { c.destroy(); resolve(busy); };
        c.once('error', e => done(e.code !== 'ENOENT'));
        c.once('connect', () => done(true));
        c.setTimeout(800, () => done(true));
    });
}

function service(dir, handle) {
    const file = path.join(dir, endpointName);
    const secret = randomBytes(48).toString('hex');
    const sockets = new Set();
    let closed = false, tail = Promise.resolve();
    const server = net.createServer(socket => {
        if (closed || sockets.size >= 6) return socket.destroy();
        sockets.add(socket);
        socket.on('error', () => socket.destroy());
        socket.on('close', () => sockets.delete(socket));
        socket.setTimeout(7800, () => socket.destroy());
        socket.write(secret.slice(32, 64) + '\n');
        let line = '', received = false;
        socket.setEncoding('utf8');
        socket.on('data', async chunk => {
            if (received || (line += chunk).length > 54000) return socket.destroy();
            if (!line.includes('\n')) return;
            received = true;
            let release;
            const live = () => !closed && !socket.destroyed;
            try {
                requireState(live() && line.indexOf('\n') === line.length-1);
                const request = parse(line, secret.slice(64));
                // A background reminder read must not reject an interactive click.
                const previous=tail;
                tail=new Promise(done=>{release=done;});
                await previous;
                requireState(live());
                const result = await handle(request, live);
                requireState(live());
                socket.end(JSON.stringify({v:1, ok:true, ...result}) + '\n');
            } catch {
                if (live()) socket.end('{"v":1,"ok":false}\n');
            } finally {
                release?.();
            }
        });
    });
    function close() {
        closed = true;
        for (const s of sockets) s.destroy();
        if (server.listening) server.close();
        try {
            if (fs.readFileSync(file,'utf8') === secret) fs.unlinkSync(file);
        } catch { /* already removed */ }
    }
    async function listen() {
        fs.mkdirSync(dir, {recursive:true});
        if (fs.existsSync(file)) {
            const old = fs.readFileSync(file, 'utf8');
            requireState(!await inUse(old) && !closed && fs.readFileSync(file,'utf8') === old);
            fs.unlinkSync(file);
        }
        requireState(!closed);
        await new Promise((resolve,reject) => {
            server.once('error',reject);
            server.listen(pipe(secret), resolve);
        });
        server.on('error',close);
        if (closed) { close(); throw Error('Closed'); }
        try { fs.writeFileSync(file, secret, {flag:'wx',mode:0o600}); }
        catch (e) { close(); throw e; }
    }
    return {listen, close};
}

const minutes = s => /^\d\d:\d\d$/.test(s) && +s.slice(0,2)<24 && +s.slice(3)<60 ? +s.slice(0,2)*60 + +s.slice(3) : -1;
const valid = t => t && !t.invalid && !t.archived && !t.waiting && !t.blocked && ['todo','doing'].includes(t.status)
    && Number.isSafeInteger(t.revision) && t.revision > 0 && typeof t.title === 'string' && t.title.trim() && t.title !== '受保护的任务';

// Keys expire on restart, at midnight and on every task revision. The interactive view has no original IDs, notes or paths.
function project({day, candidates, blocks}, salt, pins, on) {
    const targets = new Map(), tasks = [], seen = new Set();
    const ordered = [...candidates.filter(t=>t.running), ...pins.map(id=>candidates.find(t=>t.id===id)),
        ...candidates.filter(t=>t.focus), ...candidates.filter(t=>t.scheduled===day)];
    const display=on && on!==day ? candidates.filter(t=>t.scheduled===on && !t.start) : ordered;
    for (const t of display) {
        if (!valid(t) || seen.has(t.id) || tasks.length >= (on?96:3)) continue;
        const key = createHmac('sha256',salt).update(JSON.stringify([day,t.id,t.revision])).digest('hex').slice(0,32);
        const kind = on && on!==day ? 'planned' : t.running ? 'running' : t.scheduled===day ? 'today' : 'suggestion';
        const timer = kind==='planned' ? '' : t.canPause ? 'pause' : t.canStart || t.canResume ? 'start' : '';
        const finish = !!t.canFinish && !t.running && kind==='today';
        tasks.push({key, title:t.title, kind, timer, finish});
        targets.set(key,{row:t, timer, finish});
        seen.add(t.id);
    }
    const through = new Date(Date.parse(day)+44*86400000).toISOString().slice(0,10);
    const agenda = [];
    // Reserve room for the selected date and the nearest reminders even on busy calendars.
    const priority=t=>t.scheduled===day?0:t.scheduled===on?1:2;
    for (const t of [...blocks].sort((a,b)=>priority(a)-priority(b)||String(a.scheduled).localeCompare(String(b.scheduled))||String(a.start).localeCompare(String(b.start)))) {
        if (!valid(t) || !t.scheduled || (t.scheduled!==on && (t.scheduled < day || t.scheduled > through)) || agenda.length>=256) continue;
        const start=minutes(t.start), end=minutes(t.end);
        if (start>=0 && end>start) agenda.push({day:t.scheduled,start,end,title:t.title,linked:!!t.linked});
    }
    return {data:{day, tasks, blocks:agenda,...(on?{on}:{})}, targets};
}

module.exports = {service, project, parse, requireState, valid};
