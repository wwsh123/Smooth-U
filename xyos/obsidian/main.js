'use strict';

const {Plugin, Modal, FuzzySuggestModal, Notice} = require('obsidian');
const {createRequire} = require('node:module');
const path = require('node:path');

module.exports = class SmoothCompanion extends Plugin {
    async onload() {
        if (process.platform !== 'win32' || !process.env.LOCALAPPDATA) throw Error('Windows desktop required');
        const {vault}=this.app;
        const local=createRequire(path.join(vault.adapter.getBasePath(),this.manifest.dir,'main.js'));
        for (const f of ['./adapter.cjs','./bridge.cjs','./composer.cjs']) delete local.cache[local.resolve(f)];
        const {service}=local('./bridge.cjs');
        const adapter=local('./adapter.cjs');
        const active=()=>!this.stopped;
        const dir=path.join(process.env.LOCALAPPDATA,'Smooth U');
        this.changed=()=>{
            // Coalesce writes. Smooth U's directory watcher removes the empty signal.
            try { require('node:fs').writeFileSync(path.join(dir,'xyos-v1.changed'),'',{flag:'wx'}); }
            catch { /* The minute-based read remains available. */ }
        };
        const ui={
            focus:()=>this.app.workspace.containerEl.ownerDocument.defaultView.focus(),
            pick:(list,pins,toggle)=>this.pick(list,pins,toggle),
            confirm:(row,submit)=>this.confirm(row,submit),
            saved:warnings=>new Notice(warnings?.length?'逍遥 OS 已保存，请核对关联记录。':'逍遥 OS 已确认完成。')
        };
        const current=()=>{
            const host=vault[Symbol.for('xy.kernel.plugin')];
            const life=vault[Symbol.for('xy.kernel.lifecycle')];
            const xy=life?.instance;
            if (!active() || !host || host.closed || life?.stopping || life?.owner!==host || !xy?.isInitialized) throw Error('Unavailable');
            if (this.owner!==xy) {
                this.controller?.close();
                this.controller=adapter.create(host,xy,adapter.modules(host),ui,()=>active() &&
                    vault[Symbol.for('xy.kernel.lifecycle')]?.instance===xy && !host.closed && !life.stopping);
                this.owner=xy;
            }
            return this.controller;
        };
        this.stopped=false;
        // Navigation only. Never accept a file, task, or write operation from a URL.
        this.registerObsidianProtocolHandler('smooth-xyos',params=>this.app.workspace.onLayoutReady(async()=>{
            if (params?.intent==='compose') return;
            try { if (active()) await current().handle({op:'desk'},active); }
            catch { new Notice('请等逍遥 OS 就绪后打开统一执行工作台。'); }
        }));
        this.addCommand({id:'select',name:'选择或取消今日展示任务',callback:async()=>{
            try { await current().select(); }
            catch { new Notice('请确认逍遥 OS 和任务模块已就绪。'); }
        }});
        const visible=(host,lib,t)=>t && !t.locked && !t.raw_task?.locked && !t.retired &&
            !t.raw_task?.retired && !lib.today.archived(t) && lib.today.visible(host.app,t) &&
            lib.privacy.taskTitle(t,t.raw_task||t,90)!=='受保护的任务';
        const allowed=(host,lib,t)=>t?.status==='done' && visible(host,lib,t);
        this.follow=async(id)=>{
            try {
                const host=vault[Symbol.for('xy.kernel.plugin')], xy=await host.ready();
                const ready=()=>active() && !host.closed && xy?.isInitialized && !xy._unloading &&
                    vault[Symbol.for('xy.kernel.lifecycle')]?.instance===xy;
                const lib=adapter.modules(host);
                const api=(xy.task||xy.subsystems?.task).api;
                const t=await api.getDatabaseTaskTarget(id);
                if(!ready() || this.dialog || !allowed(host,lib,t) || t.task_id!==id) throw Error();
                const raw=t.raw_task||t, parentTitle=lib.privacy.taskTitle(t,raw,90);
                if(!parentTitle || parentTitle==='受保护的任务') throw Error();
                const related=await api.getDatabaseTaskTarget('JUA-'+local('./composer.cjs').nextKey(id));
                if(!ready() || this.dialog) throw Error();
                if(related){
                    if(!visible(host,lib,related) || related.raw_task?.meta_smooth_parent_task!==id) throw Error();
                    new Notice('已有后续日程 · '+parentTitle+' → '+lib.privacy.taskTitle(related,related.raw_task,90));
                    await xy.utils.taskLink.open(xy,related);
                    return;
                }
                const today=xy.utils.date('now').toISODate();
                const seed={op:'plan',kind:'event',time:'',parent:id,revision:t.revision,parentTitle,
                    text:raw.meta_smooth_next_title||parentTitle,date:raw.meta_smooth_next_date||today};
                local('./composer.cjs').open(this,host,xy,seed,ready,{Modal,Notice});
            } catch { new Notice('未创建日程。可稍后使用「为已完成待办补建关联日程」重试。'); }
        };
        this.addCommand({id:'follow',name:'为已完成待办补建关联日程',callback:async()=>{
            try {
                const host=vault[Symbol.for('xy.kernel.plugin')], xy=await host.ready();
                const lib=adapter.modules(host);
                const rows=await (xy.task||xy.subsystems?.task).api.getTasks({status:['todo','doing','done']});
                const events=new Map(rows.filter(t=>t.raw_task?.meta_smooth_parent_task && visible(host,lib,t))
                    .map(t=>[t.raw_task.meta_smooth_parent_task,(t.scheduled_date||'')+' '+lib.privacy.taskTitle(t,t.raw_task,80)]));
                const choices=rows.filter(t=>allowed(host,lib,t)).map(t=>({id:t.task_id,
                    title:lib.privacy.taskTitle(t,t.raw_task||t,90),event:events.get(t.task_id),date:t.completion_date||t.scheduled_date||''}))
                    .filter(t=>t.title && t.title!=='受保护的任务').sort((a,b)=>b.date.localeCompare(a.date));
                if(!active() || this.dialog || host.closed) return;
                const plugin=this;
                const modal=this.dialog=new class extends FuzzySuggestModal {
                    getItems(){return choices;}
                    getItemText(t){return t.date+'　'+t.title+(t.event?' → '+t.event:'');}
                    onChooseItem(t){void plugin.follow(t.id);}
                    onClose(){super.onClose();if(plugin.dialog===this)plugin.dialog=null;}
                }(this.app);
                modal.setPlaceholder('选择已完成待办，查看或补建关联日程');
                modal.open();
            } catch {new Notice('请确认逍遥任务模块已就绪。');}
        }});
        this.server=service(dir,async(request,live)=>{
            if(request.op!=='compose' && request.op!=='plan') return current().handle(request,live);
            // On cold start the companion may be mounted just before the kernel.
            for(let n=0;n<25 && !vault[Symbol.for('xy.kernel.plugin')] && active() && live();n++)
                await new Promise(resolve=>setTimeout(resolve,200));
            const host=vault[Symbol.for('xy.kernel.plugin')];
            const xy=await host?.ready?.();
            const ready=()=>active() && !!host && !host.closed && !!xy?.isInitialized && !xy._unloading &&
                vault[Symbol.for('xy.kernel.lifecycle')]?.instance===xy;
            if(!ready()||!live()||this.dialog) throw Error('Not ready');
            ui.focus();
            local('./composer.cjs').open(this,host,xy,request,ready,{Modal,Notice});
        });
        try { await this.server.listen(); }
        catch {
            this.server.close();
            new Notice('联动未启动，请检查其他库是否已启用 Smooth U 联动。');
            throw Error('Smooth U companion unavailable');
        }
    }
    onunload() {
        this.stopped=true;
        this.server?.close();
        this.controller?.close();
        this.dialog?.close();
        this.owner=this.controller=this.dialog=null;
    }
    pick(items,pins,toggle) {
        this.dialog?.close();
        const plugin=this;
        const list=this.dialog=new class extends FuzzySuggestModal {
            getItems(){return items;}
            getItemText(t){return (pins.includes(t.id)?'已选 · ':'')+t.title+'　'+(t.scheduled||'未排期');}
            onChooseItem(t){
                try { toggle(t); new Notice('已更新本次会话的优先展示顺序，未改动任务排期。'); }
                catch { new Notice('会话已变化，请重新选择。'); }
            }
            onClose(){super.onClose(); if(plugin.dialog===this) plugin.dialog=null;}
        }(this.app);
        list.setPlaceholder('今天优先展示最多 3 项，重复选择可取消优先。计时中的任务始终在前。');
        list.open();
    }
    confirm(row,submit) {
        if (this.dialog) throw Error('Another dialog is open');
        const modal=this.dialog=new Modal(this.app);
        modal.onClose=()=>{if(this.dialog===modal) this.dialog=null;};
        modal.titleEl.setText('确认执行结果');
        const box=modal.contentEl;
        box.createEl('p',{text:row.title});
        box.createEl('p',{text:'核对成果和累计实际分钟数，确认后才会完成原任务。'});
        const input=box.createEl('input',{attr:{type:'number',min:'0',step:'any','aria-label':'累计实际分钟数'}});
        const previous=row.referenceMinutes ?? row.actualMinutes;
        if (Number.isFinite(previous)) input.value=String(previous);
        const note=box.createEl('p',{attr:{role:'status'}});
        if(row.follow)box.createEl('p',{text:'后续意向 · '+row.follow.date+' '+row.follow.title});
        const actions=box.createDiv();
        actions.style.cssText='display:flex;flex-wrap:wrap;gap:8px';
        const cancel=actions.createEl('button',{text:'尚未办妥，保留待办'});
        const ok=actions.createEl('button',{text:'仅确认完成'});
        const next=actions.createEl('button',{text:'完成并安排日程…',cls:'mod-cta'});
        cancel.onclick=()=>modal.close();
        ok.onclick=()=>complete(false);
        next.onclick=()=>complete(true);
        const complete=async(schedule)=>{
            if(this.dialog!==modal || ok.disabled || this.stopped) return;
            const n=input.valueAsNumber;
            if(!Number.isFinite(n)||n<0){note.setText('请填写实际累计分钟数。');return;}
            ok.disabled=cancel.disabled=next.disabled=true;
            try {
                await submit(n);
                this.changed();
                if(this.dialog!==modal || this.stopped) return;
                modal.close();
                if(schedule) await this.follow(row.id);
            }
            catch {note.setText('操作未确认，请关闭并核对原任务，避免重复提交。');cancel.disabled=false;}
        };
        modal.open();
    }
};
