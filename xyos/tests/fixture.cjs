'use strict';

const assert = require('node:assert/strict');
const path = require('node:path');
const adapter=require('../obsidian/adapter.cjs');

function fixture() {
    const today='2026-12-31', midnight=Date.parse(today+'T00:00:00+08:00');
    const row=(name,summary,scheduled_date=today)=>({task_id:'JUA-'+name,summary,scheduled_date,revision:1,status:'todo',
        path:'Tasks/'+name+'.md',raw_task:{meta_day_start:'09:00',meta_day_end:'09:30'}});
    const rows=[row('demo','任务示例'),row('later','Later','2027-01-04'),row('private','不应显示'),row('hidden','受限路径'),row('sensitive','密码记录')];
    rows[2].raw_task.meta_private=true;
    const writes=[],drafts=[],opened=[],confirmations=[];
    let active=true;
    const api={
        getTasks:async()=>structuredClone(rows),
        getDatabaseTaskStates:ids=>rows.filter(t=>ids.includes(t.task_id)).map(t=>({...t,source_path:null})),
        getDatabaseTaskTarget:id=>structuredClone(rows.find(t=>t.task_id===id)),
        updateTask(){throw Error('Unexpected mutation');},
        async executeDayTask(input) {
            const task=rows.find(r=>r.task_id===input.taskId);
            assert.equal(input.expectedRevision,task.revision);
            assert.equal(input.singleTaskOnly,true);
            assert(['start','pause'].includes(input.action));
            input.beforeSubmit(task);
            writes.push(input.action);
            task.status=input.action==='start'?'doing':'todo';
            task.revision++;
            task.raw_task.meta_execution=JSON.stringify({version:1,seconds:0,receipts:{},days:{},runningSince:task.status==='doing'?midnight+9*3600000:null,runningDay:today});
            return {ok:true,task_id:task.task_id,taskRevision:task.revision,status:task.status};
        },
        engine:{services:{dayPlanner:{readPlan:date=>({date,revision:1,capacityMinutes:120,bufferMinutes:10})}}}
    };
    const xy={isInitialized:true,data:{source:()=>({databaseFile:'Tasks/test.sqlite'})},config:{task:{storage:{primary:'database'}}},task:{api},
        utils:{date:()=>({toISODate:()=>today,toFormat:()=> '09:00',toMillis:()=>midnight+9*3600000,startOf:()=>({toMillis:()=>midnight})}),
            taskLink:{open:(_,task)=>opened.push(task.task_id)},entrypoints:{run:(_,id,params)=>drafts.push([id,params])}},
        jotter:{dailyReportStore:{ledger:{publishedRange:()=>[]}}}};
    const vault={configDir:'.obsidian',getAbstractFileByPath:()=>null,adapter:{getBasePath:()=>path.resolve(process.env.XYOS_TEST_PLUGIN || '.')},[Symbol.for('xy.kernel.lifecycle')]:{instance:xy}};
    const host={app:{vault,metadataCache:{isUserIgnored:p=>p==='Tasks/hidden.md'}},manifest:{dir:'.'},openExecutionWorkbench:()=>({})};
    const ui={focus(){},saved(){},confirm(row,submit){confirmations.push({row,submit});}};
    const ctl=adapter.create(host,xy,adapter.modules(host),ui,()=>active);
    return {host,xy,api,rows, drafts, writes, opened, confirmations, handle:ctl.handle, call:request=>ctl.handle(request,()=>true),close(){active=false;ctl.close();}};
}
module.exports={fixture};
