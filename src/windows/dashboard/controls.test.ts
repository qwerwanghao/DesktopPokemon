import { setTimeout as delay } from "node:timers/promises";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { existsSync } from "node:fs";
import { mkdtemp, readFile, rm, mkdir, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createServer } from "vite";
import { expect, it, vi } from "vitest";
import { director, settings } from "./fixture.test-data";

// Native dialog focus, uncontrolled password inputs and WebGL teardown need a DOM.
// Keep the portable render/poll tests independent of a Chrome installation.
const chrome = "/usr/bin/google-chrome";
it.skipIf(!existsSync(chrome))(
  "runs the studio and Spotlight with a simulated desktop host and real WebGL",
  async () => {
    const profile = await mkdtemp(join(tmpdir(), "dashboard-test-"));
    const server = await createServer({
      server: { port: 0, host: "127.0.0.1", strictPort: false, hmr: false, open: false },
    });
    const browser = spawn(
      chrome,
      [
        "--headless=new",
        "--no-first-run",
        "--use-angle=swiftshader",
        "--enable-unsafe-swiftshader",
        "--disable-background-networking",
        "--remote-debugging-port=0",
        "--user-data-dir=" + profile,
        "about:blank",
      ],
      { stdio: "ignore" },
    );
    let socket: WebSocket | undefined;
    try {
      await server.listen();
      const port = await vi.waitFor(
        async () => (await readFile(join(profile, "DevToolsActivePort"), "utf8")).split("\n")[0],
        { timeout: 10000 },
      );
      const tabs = await (await fetch("http://127.0.0.1:" + port + "/json/list")).json();
      const ws = (socket = new WebSocket(
        tabs.find((t: { type: string }) => t.type === "page").webSocketDebuggerUrl,
      ));
      await once(ws, "open");
      let id = 0;
      const errors: string[] = [];
      // Issue one command at a time, ignoring unsolicited protocol events.
      function send(method: string, params: object) {
        return new Promise<unknown>((resolve, reject) => {
          const seq = ++id;
          ws.onmessage = ({ data }) => {
            const reply = JSON.parse(data);
            if (
              reply.method === "Runtime.exceptionThrown" ||
              (reply.method === "Runtime.consoleAPICalled" && reply.params.type === "error") ||
              (reply.method === "Log.entryAdded" && reply.params.entry.level === "error")
            )
              errors.push(JSON.stringify(reply.params));
            if (reply.id !== seq) return;
            if (reply.error || reply.result.exceptionDetails)
              reject(Error(method + " " + JSON.stringify(reply)));
            else resolve(reply.result.data ?? reply.result.result?.value);
          };
          ws.send(JSON.stringify({ id: seq, method, params }));
        });
      }
      const evaluate = (expression: string) => send("Runtime.evaluate", { expression, returnByValue: true });
      const until = (expression: string) =>
        vi.waitFor(async () => expect(await evaluate(expression), expression).toBe(true), { timeout: 10000 });
      for (const domain of ["Page", "Runtime", "Log"]) await send(domain + ".enable", {});
      const resize = (width: number, height: number) =>
        send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });
      const output = process.env.M8_SCREENSHOTS;
      if (output) await mkdir(output, { recursive: true });
      async function shot(name: string) {
        await delay(320);
        expect(errors, name).toEqual([]);
        const cls = await evaluate("cls");
        const shifts = await evaluate("shifts");
        if (output)
          await writeFile(
            join(output, name + ".json"),
            JSON.stringify({
              cls,
              shifts,
              errors,
              losses: await evaluate("losses"),
              width: await evaluate("innerWidth"),
              height: await evaluate("innerHeight"),
              overflow: await evaluate(
                "Math.max(0,document.documentElement.scrollWidth-document.documentElement.clientWidth)",
              ),
            }),
          );
        expect(cls, name + " " + JSON.stringify(shifts)).toBeLessThanOrEqual(0.01);
        expect(
          await evaluate("document.documentElement.scrollWidth-document.documentElement.clientWidth"),
          name,
        ).toBeLessThanOrEqual(0);
        if (output) {
          const data = await send("Page.captureScreenshot", { format: "png" });
          await writeFile(join(output, name + ".png"), Buffer.from(String(data), "base64"));
        }
      }
      async function click(selector: string) {
        await until("!!document.querySelector(" + JSON.stringify(selector) + ")");
        const pos = (await evaluate(
          "(()=>{const e=document.querySelector(" +
            JSON.stringify(selector) +
            ');e.scrollIntoView({block:"center"});const b=e.getBoundingClientRect();return {x:b.x+b.width/2,y:b.y+b.height/2}})()',
        )) as { x: number; y: number };
        for (const type of ["mousePressed", "mouseReleased"])
          await send("Input.dispatchMouseEvent", { ...pos, type, button: "left", clickCount: 1 });
      }
      const go = (n: number) => click("nav button:nth-child(" + n + ")");
      const dev = (n: number) => click(".developer button:nth-of-type(" + n + ")");
      await resize(1160, 780);
      await send("Page.addScriptToEvaluateOnNewDocument", {
        source: `
   window.isTauri=true;
   window.operations=[];window.cls=0;window.shifts=[];window.losses=0;window.heights=[];
 new PerformanceObserver(entries=>{for(const e of entries.getEntries())if(!e.hadRecentInput){window.cls+=e.value;shifts.push([e.value,...e.sources.map(s=>[s.node?.className,s.previousRect.y,s.currentRect.y])])}}).observe({type:"layout-shift",buffered:true});
 const gl=WebGL2RenderingContext.prototype,extension=gl.getExtension,locations=new WeakMap(),loc=gl.getUniformLocation,matrix=gl.uniformMatrix4fv;
 gl.getExtension=function(name){
 const e=extension.call(this,name);
 if(name==="WEBGL_lose_context"&&e&&!e.observed){
 const lose=e.loseContext.bind(e);e.observed=true;e.loseContext=()=>{losses++;lose()};
 }
 return e;
 };
 gl.getUniformLocation=function(p,name){const u=loc.call(this,p,name);if(u)locations.set(u,name);return u};
 gl.uniformMatrix4fv=function(u,t,v,...rest){if(locations.get(u)==="modelViewMatrix")window.view=Array.from(v);return matrix.call(this,u,t,v,...rest)};

   const host=new Map(); let id=0; window.emit=(name,payload)=>host.forEach(args=>{if(args.event===name)args.handler({payload})});
   const data={platform_kind:"win32",app_info:{crates:[]},director_snapshot:${JSON.stringify(director)},settings:${JSON.stringify(settings)},
    spike_list_monitors:[],spike_status:{},spike_sample_presence:{},timeline:{task_runs:[],tool_calls:[]},
    director_list_rules:[],backups:[],pet_packs_list:{available:[],rejected:[]}};
   data.director_snapshot.active=null;
 data.spike_status={stage:true,hidden:false,overlay:false};
 data.spike_list_monitors=[{id:"DISPLAY1",x:0,y:0,width:3840,height:2160,dpi_scale:1.5,is_primary:true,work_area_height:2060}];
 data.director_list_rules=["drink_water","stand_up","look_away"].map((rule_type,i)=>({rule_type,id:String(i),title:["喝水提醒","起身走走","远眺护眼"][i],enabled:i<2,schedule_json:{minutes:[45,60,20][i]}}));
 data.pet_packs_list.available=Array.from({length:36},(_,i)=>({pack_id:"pet-"+i,display_name:"外观 "+i,pack_version:"1.0",render_mode:"glb"}));
 data.audit=[];
 data.hermes_settings_get=data.settings.hermes;
 data.hermes_status={enabled:false,installed:false,version:null,gateway_state:"unknown",connection_state:"disconnected",active_profile:null,error:null,mcp_bridge_running:false};
 data.hermes_sessions_list=[];
 data.hermes_voice_disclosure={available:false,recording:false,speaking:false,level:0,partial:"",remote:false,provider_label:null,fee_notice:null,error:null};
 window.__TAURI_EVENT_PLUGIN_INTERNALS__={unregisterListener:(_,id)=>host.delete(id)};
   window.toggles=[];window.cursor=[0.5,0.5];window.stageValues=data.settings.stage;
   window.setStage=patch=>{
    Object.assign(window.stageValues,patch);emit("stage-settings",{...window.stageValues});return {...window.stageValues};
   };
   window.__TAURI_INTERNALS__={transformCallback:fn=>fn,async invoke(name,args={}){
    if(name==="plugin:event|listen"){host.set(++id,args);return id}
    const op=args.command?.op??name;
    operations.push(op);
    if(op==="director_behavior_event"){data.director_snapshot.pet_id=args.event.switch_pet;emit("director-update",{...data.director_snapshot})}
    if(op==="director_save_rule"){
      window.lastRuleEdit=args.edit;
      if(args.edit.operation==="update"){
        const rule=data.director_list_rules.find(r=>r.id===args.edit.id);
        if(rule){rule.schedule_json.minutes=args.edit.minutes;if(args.edit.work_schedule)rule.schedule_json.work_schedule=args.edit.work_schedule;if(args.edit.clear_work_schedule)delete rule.schedule_json.work_schedule;}
      }
      return null;
    }
    if(op==="director_pause_reminders"){
      const until=Date.now()+1800000;
      data.director_snapshot.paused_until_ms=until;
      emit("director-update",{...data.director_snapshot});
      return {paused_until_ms:until};
    }
    if(op==="director_resume_reminders"){
      data.director_snapshot.paused_until_ms=null;
      emit("director-update",{...data.director_snapshot});
      return null;
    }
    if(op==="director_snooze_reminder"){window.lastSnooze=args;return null}
    if(op==="director_start_rest"){window.lastRest=args;return null}
    if(op==="director_skip_batch"){window.lastSkipBatch=args;return null}
    if(op==="set_spotlight_hotkey"){data.settings.shortcuts.spotlight=args.hotkey;return {spotlight:args.hotkey,registered:true}}
    if(op==="save_stage"){
      await new Promise(resolve=>setTimeout(resolve,50));
      return setStage(args.command.stage);
    }
    if(op==="stage_preferences")return {...stageValues};
    if(op==="pet_pointer"){
      if(window.pointerFailure)throw {code:"OsFailure",detail:"runtime error: secret-value"};
      return cursor;
    }
    if(op==="zoom_pet"){window.zoom=args.scalePercent;return setStage({scale_percent:window.zoom})}
    if(op==="set_pet_ignore_cursor_events"){toggles.push(args.ignore);return args.ignore}
    if(op==="spike_window"&&args.action==="recover_stage")return setStage({click_through:false});
    if(op==="check_for_update"){
      emit("update-checking",true);
      await new Promise(resolve=>setTimeout(resolve,620));
      data.settings.update_status={target_version:"0.3.1",notes:"改善桌宠交互体验",notify:true,skipped:false,failed:false};
      emit("update-checking",false);
      return {available:true,target_version:"0.3.1"};
    }
    if(op==="save_updates"){data.settings.updates=args.command.updates;return null}
    if(op==="set_update_reminder"){
      data.settings.update_status.skipped=args.command.action==="skip";
      data.settings.update_status.notify=args.command.action==="resume";
      return null;
    }
    if(op==="install_update"){
      window.confirmedVersion=args.targetVersion;
      emit("update-progress",{step:"download",version:args.targetVersion,received:100,total:200});
      return new Promise((resolve,reject)=>{
        window.completeInstall=()=>resolve(args.targetVersion);
        window.interruptInstall=()=>reject({code:"OsFailure",detail:"runtime error: private-install-path"});
      });
    }
    if(op==="spotlight_height")heights.push(args.height);
    if(op==="open_dashboard_tab"){window.lastTab=args.tab;return null}
    if(op==="open_spotlight"){window.lastOpenSpotlight=args;return null}
    if(op==="open_chat_window"){window.lastOpenChat=args;return null}
    if(op==="hermes_mark_read"){window.lastMarkedRead=args;return null}
    if(op==="factory_wipe")window.wipeCommand=args.command;
    return op==="settings"?structuredClone(data.settings):data[op]??null;
   }};

   window.fill=(selector,value)=>{
    const input=document.querySelector(selector);
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(input,value);
    input.dispatchEvent(new Event("input",{bubbles:true}));
   };
  `,
      });
      const url = process.env.M8_PREVIEW_URL || server.resolvedUrls!.local[0];
      await send("Page.navigate", { url });

      await until("!!window.view");
      await shot("home");
      expect(await evaluate("cls")).toBeLessThanOrEqual(0.01);
      expect(
        await evaluate(
          '!!document.querySelector("img.brand-mark")&&!!document.querySelector("svg.nav-ball")&&!/AI 助手|快捷对话/.test(document.body.innerText)',
        ),
      ).toBe(true);
      await evaluate("window.before=view[0]");
      for (const [type, x] of [
        ["mousePressed", 340],
        ["mouseMoved", 465],
        ["mouseReleased", 465],
      ]) {
        await send("Input.dispatchMouseEvent", {
          type,
          x,
          y: 350,
          button: "left",
          buttons: type === "mouseReleased" ? 0 : 1,
          clickCount: 1,
        });
      }
      await until("Math.abs(view[0]-before)>.1");
      await shot("orbit");
      await click(".care-line button");
      await click(".care-line .schedule-editor .segments button:last-child");
      await click(".care-line .schedule-editor .spread > button");
      await click(".care-line form .primary");
      await until('operations.includes("director_save_rule")');
      expect(await evaluate('!!document.querySelector("dialog[open]")')).toBe(false);
      expect(await evaluate('operations.includes("director_delete_rule")')).toBe(false);
      expect(await evaluate("window.lastRuleEdit")).toMatchObject({
        operation: "update",
        id: "0",
        work_schedule: { days: [1, 2, 3, 4, 5] },
      });
      await click(".care-header .pause-control button");
      await click(".care-header .pause-menu button:first-child");
      await until('operations.includes("director_pause_reminders")&&document.body.innerText.includes("恢复提醒")');
      await click(".care-header .pause-control button");
      await until('operations.includes("director_resume_reminders")&&document.body.innerText.includes("暂停提醒")');
      await click(".feedback button");
      await click(".picker-open");
      await until('document.querySelectorAll(".picker-grid button").length===38');
      await shot("picker");
      expect(await evaluate('!document.querySelector(".picker").innerText.includes("枫糖")')).toBe(true);
      const picker = (await evaluate(`(() => {
        const buttons = [...document.querySelectorAll(".picker-grid button")];
        const rects = buttons.map(button => button.getBoundingClientRect());
        const builtins = buttons.filter(button => button.closest(".picker-builtins"));
        const avatars = [...document.querySelectorAll(".picker-grid button svg")];
        const overlaps = rects.some((a, i) => rects.slice(i + 1).some(b =>
          Math.min(a.right, b.right) - Math.max(a.left, b.left) > 0.5 &&
          Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 0.5
        ));
        return {
          buttons: buttons.length,
          builtins: builtins.length,
          avatars: avatars.length,
          minHeight: Math.min(...rects.map(rect => rect.height)),
          minBuiltinHeight: Math.min(...builtins.map(button => button.getBoundingClientRect().height)),
          contained: avatars.every(svg => {
            const icon = svg.getBoundingClientRect();
            const button = svg.closest("button").getBoundingClientRect();
            return icon.top >= button.top - 0.5 && icon.bottom <= button.bottom + 0.5;
          }),
          overlaps,
        };
      })()`)) as {
        buttons: number;
        builtins: number;
        avatars: number;
        minHeight: number;
        minBuiltinHeight: number;
        contained: boolean;
        overlaps: boolean;
      };
      if (output) await writeFile(join(output, "picker-layout.json"), JSON.stringify(picker));
      expect(picker.minHeight).toBeGreaterThanOrEqual(64);
      expect(picker.minBuiltinHeight).toBeGreaterThanOrEqual(100);
      expect(picker).toMatchObject({
        buttons: 38,
        builtins: 2,
        avatars: 2,
        contained: true,
        overlaps: false,
      });
      await evaluate('fill(".picker input","耿鬼")');
      await until('document.querySelectorAll(".picker-grid button").length===1');
      await click(".picker-grid button");
      await until('!!document.querySelector("canvas[data-pet=gengar]")');
      await shot("gengar");
      await evaluate('window.n=losses;emit("main-hidden")');
      await until('!document.querySelector("canvas")&&losses>n');
      const hits = await evaluate("operations.length");
      await delay(1100);
      expect(await evaluate("operations.length")).toBe(hits);
      await evaluate('emit("main-shown")');
      await until('!!document.querySelector("canvas")');
      await evaluate("window.n=losses");
      await go(2);
      await until('losses>n&&!document.querySelector("canvas")');
      await shot("reminders");
      await send("Animation.enable", {});
      await send("Animation.setPlaybackRate", { playbackRate: 0.25 });
      await click(".disclosure button");
      await until('document.querySelector(".collapse").getBoundingClientRect().height > 0');
      await send("Animation.setPlaybackRate", { playbackRate: 1 });
      await until('document.querySelector(".collapse").getAnimations().length === 0');
      await click(".extra label.check input");
      await until(
        '!!document.querySelector("dialog[open]")&&!operations.includes("director_set_lock_opt_in")',
      );
      await shot("lock");
      await click("dialog[open] .urgent");
      await until('operations.includes("director_set_lock_opt_in")');
      await go(3);
      await until('document.body.innerText.includes("默认关闭：不接入 Hermes")');
      await shot("hermes");
      await go(4);
      await shot("settings");
      expect(
        await evaluate(
          '!document.querySelector(".developer input").checked && /Hermes 助手/.test(document.body.innerText)&&/快捷对话/.test(document.body.innerText)&&!operations.includes("timeline")',
        ),
      ).toBe(true);
      const scale = '.stage-slider input[aria-label="桌宠大小"]';
      await evaluate(`document.querySelector('${scale}').focus()`);
      for (const type of ["keyDown", "keyUp"])
        await send("Input.dispatchKeyEvent", { type, key: "End", code: "End", windowsVirtualKeyCode: 35 });
      await until(
        'window.stageValues.scale_percent===150&&!document.querySelector(".stage-slider input").disabled',
      );
      expect(await evaluate(`document.activeElement===document.querySelector('${scale}')`)).toBe(true);
      for (let i = 0; i < 3; i++)
        for (const type of ["keyDown", "keyUp"])
          await send("Input.dispatchKeyEvent", {
            type,
            key: "ArrowLeft",
            code: "ArrowLeft",
            windowsVirtualKeyCode: 37,
          });
      await until(
        'stageValues.scale_percent===135&&document.querySelector(".stage-slider input").value==="135"',
      );
      expect(await evaluate(`document.activeElement===document.querySelector('${scale}')`)).toBe(true);
      await click('[aria-label="锁定位置"]');
      await until("stageValues.lock_position && document.querySelector('[aria-label=\"锁定位置\"]').checked");
      await click('[aria-label="完全点击穿透"]');
      await until(
        'stageValues.click_through && document.querySelector(".stage-guide").textContent.includes("托盘")',
      );
      expect(await evaluate("stageValues.scale_percent")).toBe(135);
      await shot("settings-locked");
      await click(".desktop-settings .actions button:last-child");
      await until('!stageValues.click_through&&!!document.querySelector(".feedback")');
      expect(await evaluate("stageValues.lock_position")).toBe(true);
      await click(".feedback button");
      await click(".desktop-settings .actions button:first-child");
      await until(
        'stageValues.scale_percent===100&&document.querySelector(".stage-slider input").value==="100"',
      );
      const updateHeight = await evaluate('document.querySelector(".updates").offsetHeight');
      await click(".updates .spread button");
      await until('!!document.querySelector(".update-dot")&&!!document.querySelector(".update-offer")');
      expect(await evaluate('document.querySelector(".updates").offsetHeight')).toBe(updateHeight);
      await shot("update-offer");
      await click(".update-offer > .actions > button:nth-last-child(2)");
      await until('!document.querySelector(".update-dot")&&document.body.innerText.includes("已推迟提醒")');
      await click(".update-offer > .actions > button:last-child");
      await until('!!document.querySelector(".update-dot")');
      await click(".update-offer > .actions > button:last-child");
      await until('!document.querySelector(".update-dot")&&document.body.innerText.includes("已跳过此版本")');
      await click(".update-offer > .actions > button:last-child");
      await until('!!document.querySelector(".update-dot")');
      await click(".updates .pairs label:last-child input");
      await until('!document.querySelector(".update-dot")&&document.body.innerText.includes("手动检查")');
      await click(".updates .pairs label:last-child input");
      await until('!!document.querySelector(".update-dot")');
      await click(".update-offer > .actions > button.primary");
      await until('!!document.querySelector(".updates dialog[open]")');
      expect(await evaluate('operations.includes("install_update")')).toBe(false);
      await click(".updates dialog button:first-child");
      await until('!document.querySelector(".updates dialog[open]")');
      expect(await evaluate('operations.includes("install_update")')).toBe(false);
      await click(".update-offer > .actions > button.primary");
      await click(".updates dialog button.primary");
      await until('document.querySelector(".updates progress")?.value===50');
      expect(await evaluate("window.confirmedVersion")).toBe("0.3.1");
      expect(await evaluate('document.querySelector(".updates").offsetHeight')).toBe(updateHeight);
      await shot("update-progress");
      await evaluate("window.interruptInstall()");
      await until(
        '!document.querySelector(".updates progress")&&!!document.querySelector(".feedback[role=alert]")',
      );
      await evaluate('emit("update-progress",{step:"backup",version:"0.3.1",received:0,total:null})');
      expect(await evaluate("document.body.innerText")).not.toContain("private-install-path");
      await click(".feedback button");
      await click(".update-offer > .actions > button.primary");
      await click(".updates dialog button.primary");
      await until('document.querySelector(".updates progress")?.value===50');
      await evaluate('emit("update-progress",{step:"verify",version:"0.3.1",received:0,total:null})');
      await until('document.body.innerText.includes("正在验证签名")');
      await evaluate("window.completeInstall()");
      await until('!document.querySelector(".updates progress")&&!!document.querySelector(".feedback")');
      await click(".feedback button");
      await click(".developer input");
      await delay(260);
      for (let i = 1; i <= 3; i++) {
        await dev(i);
        await delay(240);
        await evaluate('document.querySelector(".developer").scrollIntoView()');
        if (i === 1) await until('document.body.innerText.includes("今日提醒与核验")');
        if (i === 2) {
          await until('!!document.querySelector(".lab canvas")');
          expect(await evaluate('document.querySelector(".stack.page a").getAttribute("href")')).toBe(
            "?window=preview3d&pet=gengar",
          );
          await evaluate('window.n=losses;emit("main-hidden")');
          await until('!document.querySelector("canvas")&&losses>n');
          await evaluate('emit("main-shown")');
          await until('!!document.querySelector(".lab canvas")');
          await evaluate("window.n=losses");
        }
        if (i === 3)
          await until('!document.querySelector("canvas")&&losses>n&&!!document.querySelector("#wipe")');
        await shot("developer-" + i);
      }
      await evaluate('document.querySelector("#wipe button").click()');
      for (const word of ["delete", "DELETE ", " DELETE"]) {
        await evaluate(
          'fill("[name=confirmation]",' +
            JSON.stringify(word) +
            ');document.querySelector("#wipe form").requestSubmit()',
        );
        await until('document.querySelector("#wipe .urgent").disabled&&!window.wipeCommand');
      }
      await evaluate('fill("[name=confirmation]","DELETE")');
      await until('!document.querySelector("#wipe .urgent").disabled');
      await evaluate(
        'document.querySelector("[name=delete_skills]").click();document.querySelector("#wipe .urgent").click()',
      );
      await until("!!window.wipeCommand");
      expect(await evaluate("wipeCommand")).toEqual({
        op: "factory_wipe",
        confirmation: "DELETE",
        delete_pets: false,
        delete_skills: true,
      });
      await evaluate('document.querySelector("#wipe dialog").close()');
      await resize(340, 400);
      for (let i = 1; i <= 4; i++) {
        await go(i);
        await shot("compact-" + i);
      }
      await click(".developer input");
      await delay(250);
      for (let i = 1; i <= 3; i++) {
        await dev(i);
        await evaluate('document.querySelector(".developer").scrollIntoView()');
        await shot("compact-dev-" + i);
      }
      await send("Emulation.setEmulatedMedia", {
        features: [{ name: "prefers-reduced-motion", value: "reduce" }],
      });
      await go(1);
      await until('!!document.querySelector(".showcase canvas")');
      expect(
        await evaluate('getComputedStyle(document.querySelector(".picker-open")).transitionDuration'),
      ).toBe("0s");
      await send("Emulation.setEmulatedMedia", { features: [] });
      await resize(600, 540);
      await send("Page.navigate", { url: url + "?window=spotlight" });
      await until('document.body.innerText.includes("尚未接入 Hermes")');
      await shot("spotlight");
      expect(await evaluate("cls")).toBeLessThanOrEqual(0.01);
      await click(".spot-actions .primary");
      await until('window.lastTab==="hermes"&&operations.includes("hide_spotlight")');
      await evaluate('window.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape"}))');
      await until('operations.filter(op=>op==="hide_spotlight").length>=2');
      await evaluate('window.dispatchEvent(new Event("blur"))');
      await until('operations.filter(op=>op==="hide_spotlight").length>=3');

      // Connected Spotlight: streaming markdown + blur/Escape must NOT interrupt active Hermes turn + expand to chat window.
      await evaluate(`emit("hermes-event",{type:"connection_changed",connection_state:"connected",gateway_state:"running",active_profile:"u76ae-u5361-u4e18",mcp_bridge_running:true})`);
      await until('document.body.innerText.includes("展开到对话窗")');
      await evaluate(`emit("hermes-event",{type:"message_start",session_id:"sess-live-1",message_id:"m-1",profile:"u76ae-u5361-u4e18"})`);
      await evaluate(`emit("hermes-event",{type:"message_delta",session_id:"sess-live-1",message_id:"m-1",delta:"你好！\`rust\`"})`);
      await until('document.body.innerText.includes("停止生成")&&document.body.innerText.includes("你好！")');
      await evaluate('window.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape"}))');
      await evaluate('window.dispatchEvent(new Event("blur"))');
      await delay(80);
      expect(await evaluate('operations.includes("hermes_session_interrupt")')).toBe(false);
      await click(".spot-head-tools .primary");
      await until('window.lastOpenChat?.sessionId==="sess-live-1"');
      await shot("spotlight-connected");
      // Disconnecting Hermes in Dashboard immediately returns Spotlight to the guide card.
      await evaluate(`emit("hermes-event",{type:"connection_changed",connection_state:"disconnected",gateway_state:"stopped",active_profile:null,mcp_bridge_running:false})`);
      await until('document.body.innerText.includes("尚未接入 Hermes")');

      await resize(320, 320);
      await send("Page.navigate", { url: url + "?window=pet-stage" });
      await until("!!window.toggles && toggles.at(-1)===false");
      await evaluate("window.cursor=null;window.begin=operations.length");
      await until('toggles.at(-1)===true&&operations.slice(begin).filter(op=>op==="pet_pointer").length>3');
      await evaluate("window.cursor=[0.5,0.5]");
      await until("toggles.at(-1)===false");
      expect(await evaluate('!document.querySelector("[role=alert],.stage-notice")')).toBe(true);

      // Wheel zoom is coalesced, bounded, and the native WebView must not zoom.
      const wheel = (count: number, deltaY: number) =>
        evaluate(`Array.from({length:${count}},()=>!document.querySelector("canvas").dispatchEvent(
          new WheelEvent("wheel",{ctrlKey:true,deltaY:${deltaY},cancelable:true,bubbles:true})
        )).every(Boolean)`);
      expect(await wheel(20, -120)).toBe(true);
      await until("window.zoom===150");
      expect(await evaluate('operations.filter(op=>op==="zoom_pet").length')).toBe(1);
      await wheel(22, 120);
      await until("window.zoom===75");
      await evaluate("setStage({opacity_percent:50,lock_position:true})");
      await until('document.querySelector("canvas").dataset.locked==="true"');
      expect(await evaluate('document.querySelector("canvas").style.opacity')).toBe("0.5");
      const drag = () =>
        evaluate(`(() => {
        const canvas=document.querySelector("canvas");
        for (const [type,x] of [["pointerdown",160],["pointermove",180],["pointerup",180]])
          canvas.dispatchEvent(new PointerEvent(type,{button:0,buttons:type==="pointerup"?0:1,clientX:x,clientY:160,bubbles:true}));
      })()`);
      await drag();
      expect(await evaluate('operations.includes("drag_pet")')).toBe(false);
      await evaluate("setStage({lock_position:false})");
      await drag();
      await until('operations.includes("drag_pet")');

      await evaluate("setStage({click_through:true})");
      await until("toggles.at(-1)===true");
      const pointerCount = () => evaluate('operations.filter(op=>op==="pet_pointer").length');
      const muted = await pointerCount();
      await delay(350);
      expect(await pointerCount()).toBe(muted);
      await evaluate("setStage({click_through:false})");
      await until("toggles.at(-1)===false");
      await evaluate('emit("stage-hidden")');
      await until("toggles.at(-1)===true");
      const hiddenPolls = await pointerCount();
      await delay(200);
      expect(await pointerCount()).toBe(hiddenPolls);
      await evaluate('emit("stage-shown")');
      await until("toggles.at(-1)===false");

      // A real context loss must release click capture and suspend raycasting.
      await evaluate(`window.ext = document.querySelector("canvas").getContext("webgl2")
        .getExtension("WEBGL_lose_context"); ext.loseContext()`);
      await until('toggles.at(-1)===true&&!!document.querySelector(".stage-notice")');
      const lostPolls = await pointerCount();
      await delay(220);
      expect(await pointerCount()).toBe(lostPolls);
      await evaluate("ext.restoreContext()");
      await until('toggles.at(-1)===false&&!document.querySelector(".stage-notice")');
      await evaluate("window.pointerFailure=true");
      await until('!!document.querySelector(".stage-notice")');
      expect(await evaluate("document.body.innerText")).not.toMatch(/OsFailure|secret-value|runtime error/);
      await shot("stage-retry");
      await evaluate("window.pointerFailure=false");
      await until('toggles.at(-1)===false&&!document.querySelector(".stage-notice")');
      await shot("stage-recovered");
      await evaluate(`emit("director-update",{pet_id:"pikachu",mode:"standard",directive:{animation_state:"intervention_yield",expression:"concerned",target_fps_tier:"interactive",bubble_text:"喝杯水吧"},actions:[{kind:"bubble",data:"喝杯水吧"}],active:{run_id:"w1",rule_id:"water",rule_type:"drink_water",title:"喝杯水吧",rung:0,verification_class:null,started_at_ms:1,interval_minutes:60,rest_started:false,items:[{run_id:"w1",rule_id:"water",rule_type:"drink_water",title:"喝杯水吧",verification_class:null,interval_minutes:60,settled:false}]}})`);
      await until('document.body.innerText.includes("已经过去 60 分钟了")&&document.body.innerText.includes("喝过了")');
      await click('.stage-bubble-actions button[aria-expanded="false"]');
      await until('document.querySelectorAll(".stage-snooze-menu button").length===4');
      await click(".stage-snooze-menu button:nth-child(2)");
      await until('window.lastSnooze?.minutes===10&&window.lastSnooze?.all===false');
      await evaluate(`emit("director-update",{pet_id:"pikachu",mode:"standard",directive:{animation_state:"intervention_yield",expression:"concerned",target_fps_tier:"interactive",bubble_text:"休息一下吧！"},actions:[{kind:"bubble",data:"休息一下吧！"}],active:{run_id:"w2",rule_id:"water",rule_type:"drink_water",title:"休息一下吧！",rung:0,verification_class:null,started_at_ms:1,rest_started:false,items:[{run_id:"w2",rule_id:"water",rule_type:"drink_water",title:"喝杯水吧",verification_class:null,interval_minutes:60,settled:false},{run_id:"s2",rule_id:"stand",rule_type:"stand_up",title:"起来活动一下吧",verification_class:null,interval_minutes:45,settled:false},{run_id:"e2",rule_id:"eye",rule_type:"look_away",title:"放松双眼，看看远处",verification_class:null,interval_minutes:20,settled:false}]}})`);
      await until('document.body.innerText.includes("休息一下吧！")&&document.body.innerText.includes("开始休息")');
      await click(".stage-bubble-actions .stage-primary");
      await until('window.lastRest?.runId==="w2"');

      // Hermes stage bubbles follow strict priority: ActiveReminder > approval_needed > reply_ready > idle banter.
      await evaluate(`emit("director-update",{pet_id:"pikachu",mode:"standard",directive:{animation_state:"idle",expression:"happy",target_fps_tier:"idle",bubble_text:"闲聊测试"},actions:[],active:null})`);
      await until('document.body.innerText.includes("闲聊测试")');
      await evaluate(`emit("hermes-bubble",{kind:"reply_ready",preview:"后台回复已就绪",session_id:"sess-bg-1"})`);
      await until('document.body.innerText.includes("后台回复已就绪")&&document.body.innerText.includes("查看回复")');
      await evaluate(`emit("hermes-bubble",{kind:"approval_needed",summary:"执行 git status",request_id:"srq-1",session_id:"sess-bg-1"})`);
      await until('document.body.innerText.includes("需要你的确认：执行 git status")&&document.body.innerText.includes("查看审批")');
      // A later reply_ready must NOT demote an active approval_needed bubble.
      await evaluate(`emit("hermes-bubble",{kind:"reply_ready",preview:"普通回复",session_id:"sess-bg-2"})`);
      await delay(120);
      expect(await evaluate('document.body.innerText.includes("需要你的确认：执行 git status")')).toBe(true);
      // An active reminder must supersede approval_needed.
      await evaluate(`emit("director-update",{pet_id:"pikachu",mode:"standard",directive:{animation_state:"intervention_yield",expression:"concerned",target_fps_tier:"interactive",bubble_text:"喝杯水吧"},actions:[{kind:"bubble",data:"喝杯水吧"}],active:{run_id:"w3",rule_id:"water",rule_type:"drink_water",title:"喝杯水吧",rung:0,verification_class:null,started_at_ms:1,interval_minutes:60,rest_started:false,items:[{run_id:"w3",rule_id:"water",rule_type:"drink_water",title:"喝杯水吧",verification_class:null,interval_minutes:60,settled:false}]}})`);
      await until('document.body.innerText.includes("已经过去 60 分钟了")');
      // Clearing the active reminder restores the pending approval bubble; clicking opens Spotlight & marks read.
      await evaluate(`emit("director-update",{pet_id:"pikachu",mode:"standard",directive:{animation_state:"idle",expression:"content",target_fps_tier:"idle",bubble_text:null},actions:[],active:null})`);
      await until('document.body.innerText.includes("查看审批")');
      await click(".stage-hermes-bubble .stage-primary");
      await until('window.lastOpenSpotlight?.sessionId==="sess-bg-1"&&window.lastOpenSpotlight?.requestId==="srq-1"&&window.lastMarkedRead?.sessionId==="sess-bg-1"');

      // Dedicated chat window renders cleanly at desktop and compact sizes with zero CLS/overflow.
      await resize(960, 680);
      await send("Page.navigate", { url: url + "?window=chat" });
      await until('document.body.innerText.includes("新对话")&&document.body.innerText.includes("临时对话")');
      await shot("chat-desktop");
      await resize(420, 460);
      await shot("chat-compact");

      await send("Page.addScriptToEvaluateOnNewDocument", {
        source:
          'const original=HTMLCanvasElement.prototype.getContext;HTMLCanvasElement.prototype.getContext=function(type,...args){return type==="webgl2"?null:original.call(this,type,...args)}',
      });
      await send("Page.navigate", { url });
      await until('!!document.querySelector(".fallback")');
      await shot("webgl-fallback");
      expect(errors).toEqual([]);
    } finally {
      socket?.close();
      if (browser.exitCode === null && browser.kill()) await once(browser, "exit");
      await server.close();
      await rm(profile, { recursive: true, force: true, maxRetries: 4 });
    }
  },
  90000,
);
