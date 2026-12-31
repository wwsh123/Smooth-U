'use strict';

// This is the only part coupled to XYOS desktop internals. Stop on incompatible versions.
const path = require('node:path');
const {createRequire} = require('node:module');
const {randomBytes} = require('node:crypto');
const {project, requireState, valid} = require('./bridge.cjs');

function modules(host) {
    const {vault} = host.app;
    const root = path.join(vault.adapter.getBasePath(),host.manifest.dir || vault.configDir+'/plugins/xy-os');
    const load = createRequire(path.join(root,'main.js'));
    return {
        brief:load('./runtime/xy/plugin/daily-brief.cjs'),
        today:load('./runtime/xy/plugin/today-model.cjs'),
        session:load('./runtime/xy/plugin/today-session.cjs'),
        privacy:load('./runtime/xy/plugin/goal-loop-tasks.cjs'),
        personal:load('./runtime/xy/plugin/personal-state.cjs')
    };
}

// Use the desktop's own permission-filtered batch query. No report, journal or AI context on refresh.
async function collect(host, xy, lib, live) {
    let scope;
    const reader=lib.brief(host, xy, {
        async selectRows(args) {
            const selected=await lib.today.select(host.app,args);
            scope={...selected,api:args.api};
            return selected.rows;
        },
        async context() { return {achievements:[],achievementCount:0,warnings:[]}; }
    });
    try {
        const summary=await reader.load();
        reader.verify(summary);
        requireState(live() && summary.work && scope && !summary.agenda.unavailable);
        const stamp=xy.utils.date('now');
        const {day}=summary;
        const groups=xy.utils.task_groups?.build(scope.rows).byId;
        const model={...summary,prefs:lib.personal.current(host,day),
            agenda:{...summary.agenda,canEditBudget:summary.agenda.budgetRevision!=null && !!scope.api.saveDayCapacity}};
        const {data,trusted}=lib.today.build(model,scope,{nowMs:stamp.toMillis(),midnight:stamp.startOf('day').toMillis(),links:xy.utils.taskLink,groups});
        const allowed=lib.privacy.taskPermissionCheck(host.app);
        const candidates=[], blocks=[];
        const ranked=new Map([...data.running,...data.focus,...data.agenda.items].map((r,i)=>[r.id,i]));
        for(const [row,task] of trusted) {
            if (!valid(row) || !allowed(task)) continue;
            const title=lib.privacy.taskTitle(task,task.raw_task || task,90);
            if (!title || title==='受保护的任务') continue;
            const item={...row,title,focus:data.focus.includes(row)};
            if (row.start && row.end) blocks.push(item);
            if (row.canOpen && (ranked.has(row.id) || row.canBring || row.canStart || row.canResume)) candidates.push(item);
        }
        candidates.sort((a,b)=>(ranked.get(a.id)??Infinity)-(ranked.get(b.id)??Infinity));
        reader.verify(summary);
        requireState(live());
        return {day,candidates,blocks};
    } finally { reader.close(); }
}

function create(host,xy,lib,ui,active) {
    const salt=randomBytes(32);
    let pinned=[], pinnedDay, published=new Map();
    const sessions=new Set();
    const ready=()=>active() && !host.closed && xy.isInitialized && !xy._unloading && !xy._draining;
    const now=()=>xy.utils.date('now').toISODate();
    function syncDay(day) {
        if (pinnedDay!==day) { pinnedDay=day; pinned=[]; published.clear(); }
    }
    async function select() {
        const value=await collect(host,xy,lib,ready);
        syncDay(value.day);
        ui.pick(value.candidates,pinned.slice(),row=>{
            requireState(ready() && now()===value.day);
            if (pinned.includes(row.id)) pinned=pinned.filter(id=>id!==row.id);
            else pinned=[row.id,...pinned].slice(0,3);
            published.clear();
        });
    }
    async function task(action,target,live,minutes) {
        const {row:old}=target;
        const session=lib.session(host,xy);
        sessions.add(session);
        try {
            const data=await session.load();
            session.verify(data);
            requireState(live() && data.work && data.day===target.day);
            const row=[...data.running,...data.focus,...data.agenda.items,...session.choices(data)]
                .find(t=>t.id===old.id && t.revision===old.revision);
            requireState(valid(row));
            if (action==='detail') {
                requireState(row.canOpen);
                ui.focus();
                await session.details(data,row);
            } else if (action==='finish') {
                requireState(target.finish && row.canFinish && !row.running && row.scheduled===data.day);
                requireState(Number.isFinite(minutes) && minutes>=0);
                const result=await session.execute(data,row,{action:'finish',minutes});
                ui.saved(result.warnings);
            } else {
                requireState(action===target.timer && (action==='pause'?row.canPause:!row.canPause && (row.canStart || row.canResume)));
                const warnings=await session.timer(data,row);
                if (warnings?.length) ui.saved(warnings);
            }
        } finally { sessions.delete(session); session.close(); }
    }
    async function handle({op,text,key},connected) {
        const live=()=>ready() && connected();
        requireState(live());
        const day=now();
        syncDay(day);
        if (op==='read') {
            published.clear();
            const value=await collect(host,xy,lib,live);
            const {data,targets}=project(value,salt,pinned);
            requireState(value.day===day && live());
            published=targets;
            return data;
        }
        if (op==='desk') {
            ui.focus();
            requireState(await host.openExecutionWorkbench());
            return;
        }
        if (op==='draft') {
            // The built-in wizard focuses an existing modal without replacing its text.
            requireState(!xy._captureWorkbenchModals?.get('capture|'+day) || xy._captureWorkbenchModals.get('capture|'+day).closed);
            ui.focus();
            await xy.utils.entrypoints.run(xy,'hub/captureWizard.js',
                {mode:'capture',source:'Smooth U',initialText:text,date:day},{openResult:true,current:live});
            return;
        }
        const entry=published.get(key);
        requireState(entry);
        published.delete(key);
        const target={...entry,day};
        if (op==='finish') {
            requireState(target.finish);
            ui.focus();
            ui.confirm(target.row,minutes=>task('finish',target,ready,minutes));
        } else {
            await task(op,target,live);
        }
    }
    return {handle,select,close(){
        published.clear();
        for (const session of sessions) session.close();
        sessions.clear();
    }};
}
module.exports={create,modules,collect};
