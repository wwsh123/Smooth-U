'use strict';

const {test}=require('node:test');
const assert=require('node:assert/strict');
const {parse,project}=require('../obsidian/bridge.cjs');
const {fixture}=require('./fixture.cjs');
const v=1, auth='a'.repeat(32);
const processRequest=delta=>parse(JSON.stringify({v,auth,...delta}),auth);
test('strict operations, no silent task creation, auth and size limits',()=>{
    for(const obj of [{op:'create'},{op:'read',auth:'bad'},{op:'read',v:2},{op:'read',local:1},{op:'start',key:auth,local:true},{op:'desk',path:'file'},{op:'draft',text:''},
        {op:'draft',text:'文'.repeat(2800)},{op:'start',key:'bad'},{op:'pause',key:auth,extra:'x'}])assert.throws(()=>processRequest(obj));
    assert.equal(processRequest({op:'draft',text:'one'}).text,'one');
    assert.equal(processRequest({op:'read',local:true}).local,true);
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

linked('offline grants cover safe revisions and references only after explicit pairing',async()=>{
    const f=fixture();
    try {
        assert.equal((await f.call({op:'read'})).local,undefined);
        const {local}=await f.call({op:'read',local:true});
        assert.equal(Object.keys(local.allowed).length,2);
        assert.equal(local.files.length,2);
        assert.doesNotMatch(JSON.stringify(local.allowed),/JUA-|任务示例|Later|private|hidden/);
        assert.deepEqual(Object.values(local.allowed).map(item=>item[1]),[0,-1]);
        f.rows[0].raw_task.meta_private=true;
        const again=await f.call({op:'read',local:true});
        assert.equal(Object.keys(again.local.allowed).length,1);
    } finally { f.close(); }
});

const editor=require('../obsidian/composer.cjs');
test('compose is a bounded dialog request, never a tool request',()=>{
    const q={op:'compose',text:'核对笔试安排',excerpt:'示例',received:'2027-01-01'};
    assert.deepEqual(processRequest(q),q);
    for(const bad of [{op:'write'},{tool:'task.create'},{text:'a\nb'},{excerpt:'a'.repeat(2401)},{received:null}])
        assert.throws(()=>processRequest({...q,...bad}));
    assert.throws(()=>editor.parsed({kind:'write',text:'标题：example'}));
    assert.throws(()=>editor.parsed({kind:'chat',text:'标题：A\n标题：B'}));
    assert.throws(()=>editor.prompt('验证码 123456','2026-01-01'));
    assert.throws(()=>editor.prompt('x'.repeat(1501),'2026-01-01'));
});

linked('real XYOS assistant chat and manual writer with isolated provider, schedule and receipts', async()=>{
    const load=require('node:module').createRequire(require('node:path').resolve(process.env.XYOS_TEST_PLUGIN,'main.js'));
    const lib={assistant:load('./runtime/xy/plugin/assistant.cjs'),natural:load('./runtime/xy/plugin/natural-task.cjs')};
    const rows=[],writes=[],requests=[];
    const date='2099-01-04';
    const api={
        getTaskCreationContract:()=>({persistentRequestIds:true}),
        getTasks:()=>rows,
        getScheduleSnapshot:d=>({ok:true,date:d,items:[{scheduledDate:d,start:'09:30',end:'10:00',plannedMinutes:30,reservedMinutes:30}]}),
        createTask(t){writes.push(t);return {ok:true,path:'sample',task_id:'JUA-'+t.request_id};}
    };
    const xy={isInitialized:true,registry:{records:new Set(['task']),isDisabled:()=>false,isIsolated:()=>false},
        task:{api},config:{task:{storage:{primary:'database'}}},utils:{date:()=>({toISODate:()=>date})},
        ai:{plan:['sample'],providers:{sample:{type:'ollama',baseUrl:'http://localhost',model:'fixture'}},
            generateDeepSeekToolPlan(){throw Error('Wrong model');},
            generateToolPlan(input){
                requests.push(input);
                return JSON.stringify({kind:'chat',text:'标题：现场笔试\n日期：2099-01-04\n开始：09:00\n分钟：90\n地点：北楼'});
            }}};
    const host={app:{vault:{[Symbol.for('xy.kernel.lifecycle')]:{instance:xy}}}};
    const session=()=>editor.session(host,xy,lib,()=>true);
    const work=session();
    assert.equal(requests.length,0);
    const model=work.models().find(m=>m.label.includes('fixture'));
    const fields=await work.extract('北楼现场笔试',date,model.id);
    assert.equal(requests.length,1);
    assert.doesNotMatch(requests[0],/task\.create/);
    assert.equal(writes.length,0);
    await assert.rejects(work.confirm(fields));
    await assert.rejects(work.preview({...fields,minutes:''}));
    const ready=await work.preview(fields);
    assert.equal(ready.ticket.end,'10:30');
    assert.match(ready.warnings.join(''),/重叠/);
    await assert.rejects(work.confirm({...fields,title:'Changed'}));
    assert.equal(writes.length,0);
    await work.preview(fields);
    await work.confirm(fields);
    await assert.rejects(work.confirm(fields));
    work.close();
    assert.equal(writes.length,1);
    assert.equal(writes[0].task_summary,'现场笔试 · 北楼');
    assert.equal(writes[0].meta_day_end,'10:30');
    assert.equal(writes[0].scheduled_date,date);
    assert.match(writes[0].request_id,/^QTK-/);
    const manual=session();
    const task={title:'核对通知',time:'',minutes:'',date,place:''};
    await manual.preview(task);
    rows.push({summary:task.title,scheduled_date:date});
    await assert.rejects(manual.confirm(task),/未重复/);
    rows.length=0;
    await manual.preview(task);
    await manual.confirm(task);
    assert.equal(requests.length,1);
    assert.equal(writes.length,2);
    assert(!writes[1].meta_day_start);
    manual.close();
});

test('plan seeds never accept a parent, completion, invalid dates or write instructions',()=>{
    const seed={op:'plan',origin:'quick',date:'2099-01-07',kind:'todo',text:'Book room',time:''};
    assert.deepEqual(processRequest(seed),seed);
    for(const bad of [{parent:'x'},{status:'done'},{date:'2099-02-29'},{origin:'auto'},{time:'09:45'},{kind:'event',time:'25:00'}])
        assert.throws(()=>processRequest({...seed,...bad}));
    assert.throws(()=>processRequest({op:'read',on:'2099-02-29'}));
    assert.deepEqual(editor.nextHint('联系会务预约1.14日的场地',seed.date),{date:'2099-01-14',title:'场地'});
    assert.deepEqual(editor.nextHint('预约 1 月 14 日的场地',seed.date),{date:'2099-01-14',title:'场地'});
    assert.equal(editor.nextHint('预约2月30日的场地',seed.date),null);
});

linked('selected date and read-only background requests keep the right actions',async()=>{
    const f=fixture();
    try{
        const t=f.rows[1];
        t.scheduled_date='2027-03-04';
        t.raw_task={};
        const selected=await f.call({op:'read',local:true,on:t.scheduled_date});
        assert.equal(selected.tasks.length,1);
        const [{key,kind,timer,finish}]=selected.tasks;
        assert.deepEqual([kind,timer,finish],['planned','',false]);
        await f.call({op:'read'});
        await f.call({op:'detail',key});
        assert.deepEqual(f.opened,[t.task_id]);
        t.raw_task={meta_day_start:'09:00',meta_day_end:'10:00',meta_smooth_parent_task:'JUA-demo'};
        const later=await f.call({op:'read',on:t.scheduled_date});
        assert.equal(later.tasks.length,0);
        assert.equal(later.blocks.find(b=>b.day===t.scheduled_date).linked,true);
        assert.doesNotMatch(JSON.stringify(later),/JUA-demo/);
    }finally{f.close();}
});

linked('native in-memory XYOS ledger: import, start, pause, complete, explicitly confirm a single linked event',async()=>{
    const load=require('node:module').createRequire(require('node:path').resolve(process.env.XYOS_TEST_PLUGIN,'main.js'));
    const lib={natural:load('./runtime/xy/plugin/natural-task.cjs'),today:load('./runtime/xy/plugin/today-model.cjs')};
    const db=new (require('node:sqlite').DatabaseSync)(':memory:');
    const mut=load('./runtime/xy/integrations/task_mutations.cjs');
    const queries=load('./runtime/xy/integrations/task_queries.cjs');
    const f=fixture(),{host,xy,api}=f;
    try{
        load('./runtime/xy/integrations/task_writes.cjs').initialize(db);
        xy.registry={records:new Set(['task']),isDisabled:()=>false,isIsolated:()=>false};
        const read=id=>queries.get(db,id);
        const all=()=>db.prepare('SELECT task_id FROM tasks').all().map(row=>read(row.task_id));
        api.getTaskCreationContract=()=>({persistentRequestIds:true});
        api.getScheduleSnapshot=date=>({ok:true,date,items:[]});
        api.getTasks=all;
        api.getDatabaseTaskTarget=read;
        api.getDatabaseTaskStates=ids=>ids.map(id=>({...read(id),source_path:null}));
        api.createTask=input=>{
            const {id,duplicate}=mut.insert(db,input,{});
            return {...read(id),ok:true,duplicate};
        };
        api.executeDayTask=({taskId,expectedRevision,action,beforeSubmit,actualHours})=>{
            beforeSubmit(read(taskId));
            const running=action==='start';
            const updates={status:action==='finish'?'done':running?'doing':'todo',
                meta_execution:JSON.stringify({version:1,seconds:0,receipts:{},days:{},runningSince:running?Date.parse('2026-12-31T09:00:00+08:00'):null,runningDay:'2026-12-31'})};
            if(action==='finish')Object.assign(updates,{actual_hours:actualHours,meta_time_source:'manual'});
            return mut.update(db,{taskId,expectedRevision,updates},{});
        };
        const open=seed=>editor.session(host,xy,lib,()=>true,seed);
        const task={kind:'todo',title:'Book room',time:'',date:'2026-12-31',minutes:'',place:'',nextTitle:'Review',nextDate:'2099-01-14'};
        const seed={op:'plan',origin:'import',text:task.title,date:task.date,kind:task.kind,time:''};
        const first=open(seed);
        await first.preview(task);
        assert.equal(all().length,0);
        await first.confirm(task);
        assert.equal(all().length,1);
        await assert.rejects(open(seed).preview({...task,title:'Edited'}),/已经转入/);
        const row=async()=> (await f.call({op:'read',on:task.date})).tasks[0];
        await f.call({op:'start',key:(await row()).key});
        await f.call({op:'pause',key:(await row()).key});
        await f.call({op:'finish',key:(await row()).key});
        assert.equal(all()[0].status,'todo');
        assert.equal(f.confirmations[0].row.follow.title,'Review');
        await f.confirmations[0].submit(15);
        const [done]=all();
        assert.equal(done.status,'done');
        assert.equal(done.actual_hours,0.25);
        assert.equal(all().length,1);
        const follow={parent:done.task_id,revision:done.revision};
        const event={title:'Review',date:task.nextDate,kind:'event',time:'09:30',minutes:'45',place:''};
        const appointment=open(follow);
        await assert.rejects(open({...follow,revision:1}).preview(event),/状态/);
        await appointment.preview(event);
        assert.equal(all().length,1);
        await appointment.confirm(event);
        assert.equal(all().length,2);
        assert.equal(read('JUA-'+editor.nextKey(done.task_id)).raw_task.meta_smooth_parent_task,done.task_id);
        await assert.rejects(open(follow).preview({...event,time:'10:00'}),/已有后续日程/);
        const {blocks}=await f.call({op:'read',on:event.date});
        assert.deepEqual(blocks,[{day:event.date,title:event.title,start:570,end:615,linked:true}]);
    }finally{f.close();db.close();}
});
