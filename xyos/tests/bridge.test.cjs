'use strict';

const {test}=require('node:test');
const assert=require('node:assert/strict');
const {parse,project}=require('../obsidian/bridge.cjs');
const {fixture}=require('./fixture.cjs');
const v=1, auth='a'.repeat(32);
const processRequest=delta=>parse(JSON.stringify({v,auth,...delta}),auth);
test('strict operations, no silent task creation, auth and size limits',()=>{
    for(const obj of [{op:'create'},{op:'read',auth:'bad'},{op:'read',v:2},{op:'desk',path:'file'},{op:'draft',text:''},
        {op:'draft',text:'文'.repeat(2800)},{op:'start',key:'bad'},{op:'pause',key:auth,extra:'x'}])assert.throws(()=>processRequest(obj));
    assert.equal(processRequest({op:'draft',text:'one'}).text,'one');
});
test('limited, pinned, active first, deduplicated, no private fields or incomplete blocks',()=>{
    const candidates=Array.from({length:8},(_,n)=>({id:'fake-'+n,title:'Task '+n,revision:1,scheduled:'2027-01-01',status:'todo',notes:'hidden',running:n===4}));
    const {data}=project({day:'2027-01-01',candidates,blocks:[{...candidates[0],start:'08:00',end:'07:00'}]},'sample',['fake-6','fake-6']);
    assert.deepEqual(data.tasks.map(t=>t.title),['Task 4','Task 6','Task 0']);
    assert.deepEqual(data.blocks,[]);
    assert.doesNotMatch(JSON.stringify(data),/fake-|hidden/);
});
const linked=process.env.XYOS_TEST_PLUGIN?test:test.skip;
linked('uses the XYOS visibility rules, cross-year schedule and native session',async()=>{
    const f=fixture(),read=()=>f.call({op:'read'});
    try {
        const first=await read();
        assert.deepEqual(first.tasks.map(t=>t.title),['任务示例']);
        assert.deepEqual(first.blocks.map(t=>t.title),['任务示例','Later']);
        assert.equal(first.tasks[0].timer,'start');
        assert.doesNotMatch(JSON.stringify(first),/hidden|private|JUA-|Tasks\/|密码|不应显示/);
        const key=first.tasks[0].key;
        await f.call({op:'detail',key});
        assert.deepEqual(f.opened,['JUA-demo']);
        await read();
        await f.call({op:'finish',key});
        assert.equal(f.confirmations.length,1);
        assert.equal(f.writes.length,0);
        await read();
        await f.call({op:'start',key});
        await assert.rejects(f.call({op:'start',key}));
        const second=await read();
        assert.notEqual(second.tasks[0].key,key);
        assert.equal(second.tasks[0].timer,'pause');
        assert.equal(second.tasks[0].finish,false);
        await f.call({op:'pause',key:second.tasks[0].key});
        assert.deepEqual(f.writes,['start','pause']);
        await f.call({op:'draft',text:'short note'});
        assert.equal(f.drafts[0][0],'hub/captureWizard.js');
        assert.equal(f.drafts[0][1].mode,'capture');
        const third=await read();
        f.rows[0].revision++;
        await assert.rejects(f.call({op:'start',key:third.tasks[0].key}));
        assert.deepEqual(f.writes,['start','pause']);
        f.close();
        await assert.rejects(read());
    } finally { f.close(); }
});
