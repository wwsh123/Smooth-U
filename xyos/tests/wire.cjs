'use strict';

// Pass a smooth-shell test executable. Exercise Rust -> Windows pipe -> Node -> installed XYOS modules with a synthetic task API.
const assert = require('node:assert/strict');
const {promisify} = require('node:util');
const run = promisify(require('node:child_process').execFile);
const fs = require('node:fs'), os=require('node:os'),path=require('node:path');
const {service}=require('../obsidian/bridge.cjs');
const {fixture}=require('./fixture.cjs');
(async()=>{
    assert(process.argv[2] && process.env.XYOS_TEST_PLUGIN);
    const f=fixture(),dir=fs.mkdtempSync(path.join(os.tmpdir(),'xyos-wire-'));
    const server=service(dir,f.handle);
    try {
        await server.listen();
        const rival=service(dir,f.handle);
        try {await assert.rejects(rival.listen());}finally{rival.close();}
        const result=await run(process.argv[2],['--ignored','--exact','xyos::tests::wire','--nocapture'],
            {env:{...process.env,XYOS_FIXTURE_DIR:dir},timeout:30000,windowsHide:true});
        console.log(result.stdout);
        assert.deepEqual(f.writes,['start']);
        assert.equal(f.drafts[0][1].initialText,'中文\nsecond line');
    } finally {
        f.close();server.close();
        assert.deepEqual(fs.readdirSync(dir),[]);
        fs.rmdirSync(dir);
    }
})().catch(e=>{console.error(e);process.exitCode=1;});
