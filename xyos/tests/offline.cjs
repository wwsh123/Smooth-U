'use strict';

// Exercise the actual Windows read-only SQLite, DPAPI and capture paths in a disposable vault.
const assert=require('node:assert/strict');
const path=require('node:path'),fs=require('node:fs'),os=require('node:os');
const {execFileSync}=require('node:child_process');
const {DatabaseSync}=require('node:sqlite');
const {grant}=require('../obsidian/adapter.cjs');
const binary=process.argv[2];
assert(binary && process.platform==='win32');
const root=fs.mkdtempSync(path.join(os.tmpdir(),'smooth-offline-'));
const write=(file,value)=>fs.writeFileSync(path.join(root,file),JSON.stringify(value));
const enabled=['xy-os','smooth-u-xyos'];
const day='2026-12-31',next='2027-01-01';
const configDir='.obsidian';
const sqlite='example.sqlite';
const db=new DatabaseSync(path.join(root,sqlite));
try {
    fs.mkdirSync(path.join(root,configDir));
    write(configDir+'/app.json',{});
    write(configDir+'/community-plugins.json',enabled);
    db.exec('PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; CREATE TABLE tasks(task_id,summary,revision,scheduled_date,due_date,data_json,status,archived_at,priority)');
    const insert=db.prepare("INSERT INTO tasks VALUES(?,?,1,?,NULL,?,'todo',NULL,'high')");
    const rows=[];
    for(const [id,raw,date] of [['a','Example',day],['b','Tomorrow',next],['c','Not visible',day],['d','Changed',day],['e','Book room','2027-01-07'],['f','Meeting','2027-03-04']]) {
        insert.run(id,raw,date,JSON.stringify(id==='e'?{}:{meta_day_start:'09:00',meta_day_end:'10:00',...(id==='f'?{meta_smooth_parent_task:'e'}:{})}));
        if(id!=='c') rows.push({item:{id,revision:1},raw,refs:[id+'.md']});
    }
    db.exec("UPDATE tasks SET revision=2 WHERE task_id='d'");
    const host={app:{vault:{adapter:{getBasePath:()=>root},configDir,getAbstractFileByPath:()=>null}}};
    const xy={config:{task:{storage:{primary:'database'}}},data:{source:()=>({databaseFile:sqlite})}};
    write('grant.json',grant(host,xy,rows,day,new Map()));
    function step(name) {
        const before=db.prepare('SELECT * FROM tasks').all();
        const result=execFileSync(binary,['--ignored','--exact','xyos::offline::tests::standalone','--nocapture'],
            {encoding:'utf8',env:{...process.env,XYOS_FIXTURE_DIR:root,XYOS_FIXTURE_STEP:name},timeout:30000,windowsHide:true});
        assert.match(result,/1 passed/);
        assert.deepEqual(db.prepare('SELECT * FROM tasks').all(),before);
        console.log(name+' OK');
    }
    step('bind');
    const folder=path.join(root,'天机','收集'),names=fs.readdirSync(folder);
    assert.equal(names.length,1);
    assert.match(names[0],/^CAP-[A-Za-z0-9_-]+\.md$/);
    const draft=fs.readFileSync(path.join(folder,names[0]),'utf8');
    if (process.env.XYOS_TEST_PLUGIN) {
        const model= require('node:vm').runInNewContext(fs.readFileSync(path.resolve(process.env.XYOS_TEST_PLUGIN,'runtime/xy/domain/capture_draft.js'),'utf8'),{},{timeout:1000});
        const {meta,text}=model.parse(draft,names[0].slice(0,-3));
        assert.equal(meta.capture_status,'pending');
        assert.equal(meta.draft,true);
        assert.equal(meta.capture_original,text);
        assert.equal(text,'测试\n---\n- [ ] sample\n\x60\x60\x60\x60\nquote: "ok"');
        console.log('XYOS capture round trip OK');
    }
    db.exec("UPDATE tasks SET status='done' WHERE task_id='a'");
    fs.writeFileSync(path.join(root,'xyos-v1.endpoint'),'e'.repeat(96));
    step('changed');
    write('b.md','changed reference');
    step('revoked');
    write(configDir+'/community-plugins.json',['xy-os']);
    step('disabled');
} finally {
    db.close();
    assert.equal(path.dirname(root),path.resolve(os.tmpdir()));
    assert(path.basename(root).startsWith('smooth-offline-'));
    fs.rmSync(root,{recursive:true,force:true});
}
