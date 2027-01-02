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
 data.hermes_status={enabled:false,installed:false,version:null,gateway_state:"unknown",connection_state:"disconnected",active_profile:null,active_profile_display_name:null,error:null,mcp_bridge_running:false};
 data.hermes_sessions_list=[];
 data.hermes_profiles_list=[
  {name:"default",display_name:"默认",model:"claude-sonnet-4",provider:"anthropic",description:"通用助手",skill_count:4,is_default:true,has_soul:true,last_session_preview:null},
  {name:"u76ae-u5361-u4e18",display_name:"皮卡丘",model:"gpt-5",provider:"openai",description:"元气伙伴",skill_count:6,is_default:false,has_soul:true,last_session_preview:"刚刚聊完 Rust"}
 ];
 data.hermes_voice_disclosure={available:true,voice_mode_enabled:false,recording:false,speaking:false,level:0,partial:"",remote:false,provider_label:"local",fee_notice:null,stt_language:"zh",stt_enabled:true,stt_provider:"local",stt_local_model:"turbo",stt_idle_unload_seconds:0,details:"local",error:null};
 data.hermes_local_tts_status={installed:true,running:true,ready:true,autostart:true,autostart_supported:true,model:"Qwen/Qwen3-TTS-12Hz-1.7B-Base",device:"cuda",voices:["pikachu","gengar"],vram_allocated_mb:4341.6,error:null};
 window.boundsLog=[];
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
    if(op==="spotlight_height"){heights.push(args.height);boundsLog.push({height:args.height,width:args.width??null,dpr:args.dpr??null});return null}
    if(op==="spotlight_set_pinned"){window.lastPinned=args.pinned;return args.pinned}
    if(op==="spotlight_set_blur_suppressed"){window.lastBlurSuppressed=args.suppressed;window.blurSuppressedLog=window.blurSuppressedLog??[];window.blurSuppressedLog.push(args.suppressed);return args.suppressed}
    if(op==="drag_spotlight"){return null}
    if(op==="hermes_probe"){
      data.hermes_status={...data.hermes_status,installed:true,version:"1.1.2",gateway_state:"running"};
      return {...data.hermes_status};
    }
    if(op==="hermes_settings_save"){
      data.settings.hermes={...data.settings.hermes,...args.settings};
      data.hermes_settings_get=data.settings.hermes;
      data.hermes_status.enabled=!!data.settings.hermes.enabled;
      return {...data.settings.hermes};
    }
    if(op==="hermes_connect"){
      data.settings.hermes.enabled=true;
      data.hermes_status={enabled:true,installed:true,version:"1.1.2",gateway_state:"running",connection_state:"connected",active_profile:args.profile||"u76ae-u5361-u4e18",active_profile_display_name:"皮卡丘",error:null,mcp_bridge_running:true};
      return {...data.hermes_status};
    }
    if(op==="hermes_disconnect"){
      data.settings.hermes.enabled=false;
      data.hermes_status={...data.hermes_status,enabled:false,connection_state:"disconnected",mcp_bridge_running:false};
      return {...data.hermes_status};
    }
    if(op==="hermes_persona_get"||op==="hermes_memory_reset"){
      return {profile:args.profile||"u76ae-u5361-u4e18",soul_markdown:"# 皮卡丘\\n元气满满地回应。",memory_markdown:"- 偏好中文回复",user_markdown:"- Windows 开发者",memory_provider:"hermes-builtin"};
    }
    if(op==="hermes_bot_chat_open"){
      return {session:{id:"sess-bot-1",title:"Bot Chat",preview:"",started_at:1,last_active:1,message_count:(window.mockBotMessages??[]).length,ephemeral:false},messages:window.mockBotMessages??[],open_requests:[],running:false};
    }
    if(op==="hermes_complete_slash"){
      return {items:[{text:"/help",display:"/help",meta:"查看可用命令",kind:"command"},{text:"/model",display:"/model",meta:"切换当前模型",kind:"command"}],replace_from:0};
    }
    if(op==="hermes_slash_exec"){
      return {output:"可用命令：/help /model",handled:true,error:null};
    }
    if(op==="hermes_attach_bytes"){
      window.lastAttach=args;
      return {attached:true,path:"/tmp/"+args.filename,mime:args.mime,name:args.filename,bytes:12};
    }
    if(op==="hermes_voice_warm"){
      return {ok:true,provider:"local",warmed:true,action:"cached"};
    }
    if(op==="hermes_voice_transcribe"){
      return {transcript:"你好皮卡丘",provider:"local"};
    }
    if(op==="hermes_voice_speak"){
      return {data_url:"data:audio/mpeg;base64,SUQz",mime_type:"audio/mpeg",provider:"edge"};
    }
    if(op==="hermes_voice_set_language"){
      data.hermes_voice_disclosure={...data.hermes_voice_disclosure,stt_language:args.language==="auto"?"":args.language};
      return data.hermes_voice_disclosure;
    }
    if(op==="hermes_voice_set_stt_config"){
      const p=args.patch??{};
      data.hermes_voice_disclosure={
        ...data.hermes_voice_disclosure,
        ...(p.enabled!==undefined?{stt_enabled:p.enabled}:{}),
        ...(p.language!==undefined?{stt_language:p.language==="auto"?"":p.language}:{}),
        ...(p.local_model!==undefined?{stt_local_model:p.local_model}:{}),
        ...(p.idle_unload_seconds!==undefined?{stt_idle_unload_seconds:p.idle_unload_seconds}:{}),
      };
      return data.hermes_voice_disclosure;
    }
    if(op==="hermes_local_tts_status") return {...data.hermes_local_tts_status};
    if(op==="hermes_local_tts_stop"){
      data.hermes_local_tts_status={...data.hermes_local_tts_status,running:false,ready:false,vram_allocated_mb:null};
      return {...data.hermes_local_tts_status};
    }
    if(op==="hermes_local_tts_start"){
      data.hermes_local_tts_status={...data.hermes_local_tts_status,running:true,ready:true,vram_allocated_mb:4341.6};
      return {...data.hermes_local_tts_status};
    }
    if(op==="hermes_local_tts_set_autostart"){
      data.hermes_local_tts_status={...data.hermes_local_tts_status,autostart:!!args.enabled};
      return {...data.hermes_local_tts_status};
    }
    if(op==="hermes_prompt_submit"){window.lastPrompt=args;return {queued:false}}
    if(op==="open_dashboard_tab"){window.lastTab=args.tab;return null}
    if(op==="open_spotlight"){window.lastOpenSpotlight=args;return null}
    if(op==="hermes_mark_read"){window.lastMarkedRead=args;return null}
    if(op==="factory_wipe")window.wipeCommand=args.command;
    return op==="settings"?structuredClone(data.settings):data[op]??null;
   }};

   window.fill=(selector,value)=>{
    const input=document.querySelector(selector);
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(input,value);
    input.dispatchEvent(new Event("input",{bubbles:true}));
   };
   window.fillTextarea=(selector,value)=>{
    const el=document.querySelector(selector);
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,"value").set.call(el,value);
    el.dispatchEvent(new Event("input",{bubbles:true}));
   };
   window.mockMediaTracksStopped=0;
   Object.defineProperty(navigator,"mediaDevices",{configurable:true,value:{
    enumerateDevices:async()=>[{kind:"audioinput",deviceId:"mic-1",label:"Mock Mic"}],
    addEventListener:()=>{},
    removeEventListener:()=>{},
    getUserMedia:async()=>{
      if(window.micDelayMs){await new Promise(r=>setTimeout(r,window.micDelayMs));}
      if(window.micShouldFail){const e=new Error("denied");e.name="NotFoundError";throw e;}
      return {getTracks:()=>[{stop:()=>{window.mockMediaTracksStopped++}}]};
    },
   }});
   window.AudioContext=class MockAudioContext{
    constructor(){this.sampleRate=16000;this.destination={};}
    createMediaStreamSource(){return {connect:()=>{},disconnect:()=>{}};}
    createScriptProcessor(){return {connect:()=>{},disconnect:()=>{},onaudioprocess:null};}
    createGain(){return {gain:{value:1},connect:()=>{},disconnect:()=>{}};}
    async resume(){}
    async close(){}
   };
  `,
      });
      const url = process.env.M8_PREVIEW_URL || server.resolvedUrls!.local[0];
      await send("Page.navigate", { url });

      await until("!!window.view");
      await shot("home");
      // Maximized (1920x1080) Overview must stretch seamlessly to the bottom edge.
      await resize(1920, 1080);
      await delay(120);
      const maxLayout = (await evaluate(`(() => {
        const nav = document.querySelector("nav").getBoundingClientRect();
        const showcase = document.querySelector(".showcase").getBoundingClientRect();
        const care = document.querySelector(".care").getBoundingClientRect();
        return {
          navBottom: Math.round(nav.bottom),
          showcaseBottom: Math.round(showcase.bottom),
          careBottom: Math.round(care.bottom),
          overflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
        };
      })()`)) as { navBottom: number; showcaseBottom: number; careBottom: number; overflow: number };
      expect(maxLayout.overflow).toBeLessThanOrEqual(0);
      expect(Math.abs(maxLayout.navBottom - maxLayout.showcaseBottom)).toBeLessThanOrEqual(2);
      expect(Math.abs(maxLayout.showcaseBottom - maxLayout.careBottom)).toBeLessThanOrEqual(2);
      expect(maxLayout.showcaseBottom).toBeGreaterThanOrEqual(1040);
      await resize(1160, 780);
      await delay(100);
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
      // Plain-Chinese mode description + Advanced disclosure free of internal jargon.
      expect(
        await evaluate(
          '!!document.querySelector(".mode-summary") && document.querySelector(".mode-summary").innerText.trim().length > 8',
        ),
      ).toBe(true);
      await send("Animation.enable", {});
      await send("Animation.setPlaybackRate", { playbackRate: 0.25 });
      await click(".disclosure button");
      await until('document.querySelector(".collapse").getBoundingClientRect().height > 0');
      await send("Animation.setPlaybackRate", { playbackRate: 1 });
      await until('document.querySelector(".collapse").getAnimations().length === 0');
      expect(
        await evaluate(
          '!/L1-OptIn|\\bR[0-4]\\b|\\[V1-Optional\\]/.test(document.querySelector("main").innerText)',
        ),
      ).toBe(true);
      await click(".extra label.check input");
      await until(
        '!!document.querySelector("dialog[open]")&&!operations.includes("director_set_lock_opt_in")',
      );
      await shot("lock");
      await click("dialog[open] .urgent");
      await until('operations.includes("director_set_lock_opt_in")');
      await go(3);
      await until('document.body.innerText.includes("默认关闭：不开启智能体")');
      await shot("hermes");
      // Probe & connect Hermes to verify v0.5.1 Dashboard Hermes tab UX.
      await click('section[aria-labelledby="hermes-master-title"] .actions button:first-child');
      await until('document.body.innerText.includes("已检测到本机 Hermes")');
      await click('section[aria-labelledby="hermes-master-title"] .actions button.primary');
      await until('document.body.innerText.includes("宝可梦智能体")');
      const hermesLayout = (await evaluate(`(() => {
        const text = document.querySelector("main").innerText;
        const disclosures = [...document.querySelectorAll('section[aria-labelledby="hermes-persona-title"] .disclosure > button')];
        const segBtns = [...document.querySelectorAll('section[aria-labelledby="hermes-voice-title"] .segments button')];
        const segWraps = segBtns.map((btn) => {
          const range = document.createRange();
          range.selectNodeContents(btn);
          return range.getClientRects().length;
        });
        const feedback = document.querySelector(".feedback")?.getBoundingClientRect() ?? null;
        const resetBtn = [...document.querySelectorAll("button")].find((b) => b.textContent?.includes("重置内置记忆"))?.getBoundingClientRect() ?? null;
        const overlapsReset = !!(feedback && resetBtn &&
          Math.min(feedback.right, resetBtn.right) - Math.max(feedback.left, resetBtn.left) > 0.5 &&
          Math.min(feedback.bottom, resetBtn.bottom) - Math.max(feedback.top, resetBtn.top) > 0.5);
        return {
          hasTitle: text.includes("宝可梦智能体"),
          hasFriendlyName: text.includes("皮卡丘"),
          hasRawSlug: text.includes("u76ae-u5361-u4e18"),
          hasMaple: text.includes("枫糖") || !!document.querySelector('[data-pet="maple"]'),
          disclosureCount: disclosures.length,
          allCollapsed: disclosures.every((b) => b.getAttribute("aria-expanded") === "false"),
          segCount: segBtns.length,
          segAllSingleLine: segWraps.length === 9 && segWraps.every((n) => n === 1),
          hasFeedback: !!feedback,
          hasResetBtn: !!resetBtn,
          overlapsReset,
        };
      })()`)) as {
        hasTitle: boolean;
        hasFriendlyName: boolean;
        hasRawSlug: boolean;
        hasMaple: boolean;
        disclosureCount: number;
        allCollapsed: boolean;
        segCount: number;
        segAllSingleLine: boolean;
        hasFeedback: boolean;
        hasResetBtn: boolean;
        overlapsReset: boolean;
      };
      expect(hermesLayout).toEqual({
        hasTitle: true,
        hasFriendlyName: true,
        hasRawSlug: false,
        hasMaple: false,
        disclosureCount: 3,
        allCollapsed: true,
        segCount: 9,
        segAllSingleLine: true,
        hasFeedback: true,
        hasResetBtn: true,
        overlapsReset: false,
      });
      await evaluate(`(() => {
        const sel = document.querySelector('select[aria-label="本地语音识别模型"]');
        Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "value").set.call(sel, "small");
        sel.dispatchEvent(new Event("change", { bubbles: true }));
      })()`);
      await until('document.querySelector(\'select[aria-label="本地语音识别模型"]\').value==="small"');
      await evaluate(`(() => {
        const btn = [...document.querySelectorAll('section[aria-labelledby="hermes-voice-title"] .segments button')].find((b) => b.textContent?.trim() === "5 分钟");
        btn.click();
      })()`);
      await until('[...document.querySelectorAll(\'section[aria-labelledby="hermes-voice-title"] .segments button\')].find((b) => b.textContent?.trim() === "5 分钟").getAttribute("aria-pressed")==="true"');
      await evaluate(`(() => {
        const stopBtn = [...document.querySelectorAll('section[aria-labelledby="hermes-local-tts-title"] button')].find((b) => b.textContent?.includes("停止服务"));
        stopBtn.click();
      })()`);
      await until('document.querySelector(\'section[aria-labelledby="hermes-local-tts-title"]\').innerText.includes("已停止")');
      await click('[aria-label="开机自动启动本地语音合成服务"]');
      await until('!document.querySelector(\'[aria-label="开机自动启动本地语音合成服务"]\').checked');
      await shot("hermes-connected");
      await click(".feedback button");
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
      const resizeSpotlight = (width: number, height: number) =>
        send("Emulation.setDeviceMetricsOverride", {
          width,
          height,
          deviceScaleFactor: 1,
          mobile: false,
          screenWidth: 1920,
          screenHeight: 1080,
        });
      await resizeSpotlight(640, 160);
      await send("Page.navigate", { url: url + "?window=spotlight" });
      await until('document.body.innerText.includes("尚未开启智能体")');
      await shot("spotlight");
      expect(await evaluate("cls")).toBeLessThanOrEqual(0.01);
      await click(".spot-actions .primary");
      await until('window.lastTab==="hermes"&&operations.includes("hide_spotlight")');
      await evaluate('window.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape"}))');
      await until('operations.filter(op=>op==="hide_spotlight").length>=2');
      await evaluate('window.dispatchEvent(new Event("blur"))');
      await until('operations.filter(op=>op==="hide_spotlight").length>=3');

      // Connected Spotlight: v0.5.1 minimal single-row header, auto-resizing textarea, slash popover,
      // attachment chip, non-sticky mic error recovery, and pin vs blur-hide without interrupting turns.
      await evaluate(`emit("hermes-event",{type:"connection_changed",connection_state:"connected",gateway_state:"running",active_profile:"u76ae-u5361-u4e18",active_profile_display_name:"皮卡丘",mcp_bridge_running:true})`);
      await until('!!document.querySelector(".spotlight-connected .spot-head")&&operations.includes("hermes_bot_chat_open")');
      // Simulate real Tauri window resizing feedback loop starting from 640x160.
      let simWidth = 640;
      let simHeight = 160;
      for (let step = 0; step < 5; step++) {
        await delay(50);
        const latest = (await evaluate("boundsLog.at(-1) ?? null")) as {
          width?: number;
          height: number;
        } | null;
        if (!latest) continue;
        const nextW = latest.width ?? simWidth;
        const nextH = latest.height;
        if (nextW === simWidth && nextH === simHeight) break;
        simWidth = nextW;
        simHeight = nextH;
        await resizeSpotlight(simWidth, simHeight);
      }
      expect(await evaluate("window.screen.availHeight")).toBe(1080);
      const spotBoundsCheck = (await evaluate(`(() => {
        const head = document.querySelector(".spot-head")?.getBoundingClientRect();
        const ta = document.querySelector(".chat-textarea")?.getBoundingClientRect();
        const sendBtn = document.querySelector(".chat-send-btn")?.getBoundingClientRect();
        return {
          innerW: window.innerWidth,
          innerH: window.innerHeight,
          headH: head?.height ?? 0,
          taH: ta?.height ?? 0,
          taBottom: ta?.bottom ?? 9999,
          sendH: sendBtn?.height ?? 0,
          sendBottom: sendBtn?.bottom ?? 9999,
        };
      })()`)) as {
        innerW: number;
        innerH: number;
        headH: number;
        taH: number;
        taBottom: number;
        sendH: number;
        sendBottom: number;
      };
      expect(spotBoundsCheck.innerH).toBeGreaterThanOrEqual(108);
      expect(spotBoundsCheck.headH).toBeGreaterThan(0);
      expect(spotBoundsCheck.taH).toBeGreaterThan(0);
      expect(spotBoundsCheck.sendH).toBeGreaterThan(0);
      expect(spotBoundsCheck.taBottom).toBeLessThanOrEqual(spotBoundsCheck.innerH + 1);
      expect(spotBoundsCheck.sendBottom).toBeLessThanOrEqual(spotBoundsCheck.innerH + 1);
      const spotHeader = (await evaluate(`(() => {
        const head = document.querySelector(".spot-head");
        const headRect = head.getBoundingClientRect();
        const text = head.innerText;
        const buttons = [...head.querySelectorAll("button")];
        const firstTop = buttons[0]?.getBoundingClientRect().top ?? 0;
        const singleRow = buttons.length === 4 && buttons.every((b) => Math.abs(b.getBoundingClientRect().top - firstTop) <= 4);
        return {
          text,
          singleRow,
          headHeight: Math.round(headRect.height),
          hasFriendlyName: text.includes("皮卡丘"),
          hasRawSlug: text.includes("u76ae-u5361-u4e18"),
          hasControls: text.includes("清空") && text.includes("加宽") && text.includes("固定") && text.includes("收起"),
          hasLegacy: /新对话|临时|展开到对话窗/.test(text),
        };
      })()`)) as {
        text: string;
        singleRow: boolean;
        headHeight: number;
        hasFriendlyName: boolean;
        hasRawSlug: boolean;
        hasControls: boolean;
        hasLegacy: boolean;
      };
      expect(spotHeader).toMatchObject({
        singleRow: true,
        hasFriendlyName: true,
        hasRawSlug: false,
        hasControls: true,
        hasLegacy: false,
      });
      expect(spotHeader.headHeight).toBeLessThanOrEqual(56);

      // Dragging the header identity invokes native drag_spotlight; clicking header buttons does not.
      const dragsBeforeHeader = (await evaluate('operations.filter(op=>op==="drag_spotlight").length')) as number;
      const idPos = (await evaluate(
        '(()=>{const b=document.querySelector(".spot-identity").getBoundingClientRect();return {x:b.x+20,y:b.y+b.height/2}})()',
      )) as { x: number; y: number };
      await send("Input.dispatchMouseEvent", { ...idPos, type: "mousePressed", button: "left", clickCount: 1 });
      await send("Input.dispatchMouseEvent", { ...idPos, type: "mouseReleased", button: "left", clickCount: 1 });
      await until(`operations.filter(op=>op==="drag_spotlight").length===${dragsBeforeHeader + 1}`);

      // Wide toggle requests 860px via spotlight_height and toggles back to 640px without clipping.
      await click('.spot-head-tools button[aria-label="加宽对话窗口"]');
      await until('boundsLog.some(b=>b.width===860)');
      expect(await evaluate('operations.filter(op=>op==="drag_spotlight").length')).toBe(
        dragsBeforeHeader + 1,
      );
      const wideReq = (await evaluate("boundsLog.at(-1)")) as { width?: number; height: number };
      await resizeSpotlight(wideReq.width ?? 860, wideReq.height);
      await delay(50);
      expect(
        await evaluate(
          '(() => { const ta = document.querySelector(".chat-textarea")?.getBoundingClientRect(); return Boolean(ta && ta.height > 0 && ta.bottom <= window.innerHeight + 1); })()',
        ),
      ).toBe(true);
      await click('.spot-head-tools button[aria-label="切换为紧凑宽度"]');
      await until('boundsLog.at(-1)?.width===640');
      const compactReq = (await evaluate("boundsLog.at(-1)")) as { width?: number; height: number };
      await resizeSpotlight(compactReq.width ?? 640, compactReq.height);

      // Auto-resizing textarea: no scrollbar overflow on short text, grows on multi-line input.
      await evaluate('fillTextarea(".chat-textarea","你好皮卡丘")');
      await delay(60);
      const shortTa = (await evaluate(`(() => {
        const ta = document.querySelector(".chat-textarea");
        return {
          height: ta.getBoundingClientRect().height,
          overflow: ta.scrollHeight - ta.clientHeight,
          overflowY: getComputedStyle(ta).overflowY,
        };
      })()`)) as { height: number; overflow: number; overflowY: string };
      expect(shortTa.overflow).toBeLessThanOrEqual(1);
      expect(shortTa.overflowY).toBe("hidden");
      await evaluate('fillTextarea(".chat-textarea","第一行\\n第二行\\n第三行\\n第四行")');
      await until(`document.querySelector(".chat-textarea").getBoundingClientRect().height > ${shortTa.height + 20}`);

      // Slash command completion popover appears on "/h" and hides when cleared.
      await evaluate('fillTextarea(".chat-textarea","/h")');
      await until('!!document.querySelector(".chat-slash-popover")&&document.querySelector(".chat-slash-popover").innerText.includes("/help")');
      await evaluate('fillTextarea(".chat-textarea","")');
      await until('!document.querySelector(".chat-slash-popover")');

      // Clicking '+' suppresses blur-hide while the OS file picker is open, and cancel+focus releases it.
      const hidesBeforeAttach = (await evaluate('operations.filter(op=>op==="hide_spotlight").length')) as number;
      await evaluate(`(() => {
        const input = document.querySelector(".chat-file-input");
        const origClick = input.click.bind(input);
        input.click = () => { window.fileInputClicked = true; };
        window.__origFileClick = origClick;
      })()`);
      await click('button[aria-label="添加附件"]');
      await until('window.fileInputClicked===true&&window.lastBlurSuppressed===true');
      await evaluate('window.dispatchEvent(new Event("blur"))');
      await delay(80);
      expect(await evaluate('operations.filter(op=>op==="hide_spotlight").length')).toBe(hidesBeforeAttach);
      await evaluate(`(() => {
        const input = document.querySelector(".chat-file-input");
        input.dispatchEvent(new Event("cancel"));
        window.dispatchEvent(new Event("focus"));
        input.click = window.__origFileClick;
      })()`);
      await until('window.lastBlurSuppressed===false');

      // File attachment chip via file input uploads and renders cleanly, then removes cleanly.
      await evaluate(`(() => {
        const input = document.querySelector(".chat-file-input");
        const dt = new DataTransfer();
        dt.items.add(new File(["png-bytes"], "note.png", { type: "image/png" }));
        input.files = dt.files;
        input.dispatchEvent(new Event("change", { bubbles: true }));
      })()`);
      await until('operations.includes("hermes_attach_bytes")&&!!document.querySelector(".chat-att-chip")&&document.querySelector(".chat-att-chip").innerText.includes("note.png")');
      await click(".chat-att-remove");
      await until('!document.querySelector(".chat-att-chip")');

      // Reconnecting state shows inline banner without dropping Spotlight into disconnected guide card.
      await evaluate(`emit("hermes-event",{type:"connection_changed",connection_state:"reconnecting",gateway_state:"running",active_profile:"u76ae-u5361-u4e18",mcp_bridge_running:false})`);
      await until('!!document.querySelector(".spot-reconnect-strip")');
      expect(await evaluate('document.body.innerText.includes("尚未开启智能体")')).toBe(false);
      await evaluate(`emit("hermes-event",{type:"connection_changed",connection_state:"connected",gateway_state:"running",active_profile:"u76ae-u5361-u4e18",mcp_bridge_running:true})`);
      await until('!document.querySelector(".spot-reconnect-strip")');

      // Mic error shows fallback notice and NEVER permanently disables the mic button.
      await evaluate("window.micShouldFail=true");
      await click(".chat-mic-btn");
      await until('!!document.querySelector(".chat-voice-fallback")');
      expect(await evaluate('document.querySelector(".chat-mic-btn").disabled')).toBe(false);
      await evaluate("window.micShouldFail=false");

      // Quick click enters hands-free dictation strip cleanly, and '取消' exits without hiding Spotlight.
      await click(".chat-mic-btn");
      await until('!!document.querySelector(".chat-dictation-strip")');
      await click('.chat-dictation-strip button:not(.primary)');
      await until('!document.querySelector(".chat-dictation-strip")');

      // Clicking '语音聊天' enters dedicated Voice Chat Dock cleanly; Esc exits Voice Chat without hiding Spotlight.
      const hidesBeforeVoiceChat = (await evaluate('operations.filter(op=>op==="hide_spotlight").length')) as number;
      await click(".chat-voice-mode-btn");
      await until('!!document.querySelector(".chat-voice-dock")');
      await evaluate('window.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape"}))');
      await until('!document.querySelector(".chat-voice-dock")');
      expect(await evaluate('operations.filter(op=>op==="hide_spotlight").length')).toBe(hidesBeforeVoiceChat);

      // Entering dictation immediately after Voice Chat with slow Bluetooth mic reopen (700ms)
      // and releasing pointer after 450ms MUST NOT abort with "录音太短".
      await evaluate("window.micDelayMs=700");
      await evaluate(`(() => {
        const btn = document.querySelector(".chat-mic-btn");
        btn.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0, pointerId: 1 }));
      })()`);
      await until('document.body.innerText.includes("正在开启麦克风")');
      await delay(450);
      await evaluate(`(() => {
        const btn = document.querySelector(".chat-mic-btn");
        btn.dispatchEvent(new PointerEvent("pointerup", { bubbles: true, button: 0, pointerId: 1 }));
      })()`);
      await until('!!document.querySelector(".chat-dictation-strip[data-phase=\\"recording\\"]")');
      expect(await evaluate('document.body.innerText.includes("录音太短")')).toBe(false);
      await click('.chat-dictation-strip button:not(.primary)');
      await until('!document.querySelector(".chat-dictation-strip")');
      await evaluate("window.micDelayMs=0");

      // Streaming turn + tool events (tool chips MUST stay hidden) + pin vs blur-hide.
      await evaluate(`emit("hermes-event",{type:"message_start",session_id:"sess-bot-1",message_id:"m-1",profile:"u76ae-u5361-u4e18"})`);
      await evaluate(`emit("hermes-event",{type:"tool_start",session_id:"sess-bot-1",message_id:"m-1",tool:{id:"tool-1",name:"terminal",status:"running",summary:"ls -la"}})`);
      await evaluate(`emit("hermes-event",{type:"tool_progress",session_id:"sess-bot-1",message_id:"m-1",tool_id:"tool-1",summary:"running..."})`);
      await evaluate(`emit("hermes-event",{type:"tool_complete",session_id:"sess-bot-1",message_id:"m-1",tool_id:"tool-1",status:"completed",summary:"done",duration_ms:210})`);
      await evaluate(`emit("hermes-event",{type:"tool_start",session_id:"sess-bot-1",message_id:"m-1",tool:{id:"tool-2",name:"execute_code",status:"completed",summary:"python"}})`);
      await evaluate(`emit("hermes-event",{type:"message_delta",session_id:"sess-bot-1",message_id:"m-1",delta:"你好！\`rust\`"})`);
      await until('document.body.innerText.includes("停止生成")&&document.body.innerText.includes("你好！")');
      expect(await evaluate('document.querySelectorAll(".chat-tool-chip").length')).toBe(0);
      await click('.spot-head-tools button[aria-label="固定窗口"]');
      await until('window.lastPinned===true');
      const hidesBeforePinBlur = (await evaluate('operations.filter(op=>op==="hide_spotlight").length')) as number;
      await evaluate('window.dispatchEvent(new Event("blur"))');
      await delay(80);
      expect(await evaluate('operations.filter(op=>op==="hide_spotlight").length')).toBe(hidesBeforePinBlur);
      expect(await evaluate('operations.includes("hermes_session_interrupt")')).toBe(false);
      await click('.spot-head-tools button[aria-label="取消固定窗口"]');
      await until('window.lastPinned===false');
      await evaluate('window.dispatchEvent(new Event("blur"))');
      await until(`operations.filter(op=>op==="hide_spotlight").length===${hidesBeforePinBlur + 1}`);
      await evaluate('window.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape"}))');
      await delay(80);
      expect(await evaluate('operations.includes("hermes_session_interrupt")')).toBe(false);
      await shot("spotlight-connected");
      // Multi-turn long streaming reply under a host viewport cap (simulating WebView2 text zoom
      // where Rust's max logical height yields fewer CSS px than --spot-max-h).
      const HOST_MAX_H = 520;
      const syncCappedSpotlight = async () => {
        for (let step = 0; step < 6; step++) {
          await delay(50);
          const latest = (await evaluate("boundsLog.at(-1) ?? null")) as {
            width?: number;
            height: number;
          } | null;
          if (!latest) continue;
          const nextW = latest.width ?? simWidth;
          const nextH = Math.min(latest.height, HOST_MAX_H);
          if (nextW === simWidth && nextH === simHeight) break;
          simWidth = nextW;
          simHeight = nextH;
          await resizeSpotlight(simWidth, simHeight);
        }
      };
      await evaluate(
        `emit("hermes-event",{type:"message_complete",session_id:"sess-bot-1",message_id:"m-1",content:"你好！搭档，我在袖口里等着呢，水杯现在在手边吗？\\n\\n如果准备好了，我们随时开始。"})`,
      );
      await evaluate(
        `emit("hermes-event",{type:"message_start",session_id:"sess-bot-1",message_id:"m-2",profile:"u76ae-u5361-u4e18"})`,
      );
      const longChunks = [
        "### 我是谁\n\n我是**健康督察小皮卡**，住在你桌面上的小小看护员。\n\n",
        "- **我干什么**：盯喝水、久坐起身、看远处护眼这三件小事，每次只提一个动作。\n",
        "- **我的口袋**：一盒想象中的小星星，你每认真照顾自己一次我就画一道闪电。\n",
        "- **我的三板斧**：电光一闪追到鼠标边指杯子；电磁波先亮灯预警再提醒；十万伏特只在允许档位生效。\n",
        "- **我的规矩**：不数落、不指责，你忙我就趴下，开全屏我就静音守候。\n\n",
        "```rust\nfn remind_water(minutes: u32) -> &'static str {\n    if minutes >= 60 { \"喝杯水吧\" } else { \"继续专注\" }\n}\n```\n\n",
        "补充说明第一段：当你连续编码超过一小时，起身走动两分钟并眺望窗外远处可以显著缓解肩颈与眼部疲劳。\n\n",
        "补充说明第二段：如果手头正在排查关键问题，可以随时点击稍后提醒，延期期间不会误记为已完成。\n\n",
        "补充说明第三段：所有涉及敏感命令或系统状态的操作都需要你的明确审批，未核验不会宣称成功。\n\n",
        "那我先问一句：现在你想让我先守着哪一件——喝水、起身，还是眼睛？",
      ];
      for (const chunk of longChunks) {
        await evaluate(
          `emit("hermes-event",{type:"message_delta",session_id:"sess-bot-1",message_id:"m-2",delta:${JSON.stringify(chunk)}})`,
        );
        await syncCappedSpotlight();
      }
      await evaluate(
        `emit("hermes-event",{type:"message_complete",session_id:"sess-bot-1",message_id:"m-2"})`,
      );
      await until('!document.body.innerText.includes("停止生成")');
      await syncCappedSpotlight();
      expect(await evaluate("boundsLog.some((b) => b.height >= 520)")).toBe(true);
      const longLayout = (await evaluate(`(() => {
        const root = document.querySelector(".spotlight")?.getBoundingClientRect();
        const head = document.querySelector(".spot-head")?.getBoundingClientRect();
        const stream = document.querySelector(".chat-stream");
        const streamRect = stream?.getBoundingClientRect();
        const composer = document.querySelector(".chat-composer")?.getBoundingClientRect();
        const ta = document.querySelector(".chat-textarea")?.getBoundingClientRect();
        const sendBtn = document.querySelector(".chat-send-btn")?.getBoundingClientRect();
        return {
          innerH: window.innerHeight,
          rootH: root?.height ?? 9999,
          headTop: head?.top ?? -1,
          headH: head?.height ?? 0,
          headBottom: head?.bottom ?? 9999,
          streamH: streamRect?.height ?? 0,
          streamBottom: streamRect?.bottom ?? 9999,
          streamScrollH: stream?.scrollHeight ?? 0,
          streamClientH: stream?.clientHeight ?? 0,
          composerTop: composer?.top ?? -1,
          composerH: composer?.height ?? 0,
          composerBottom: composer?.bottom ?? 9999,
          taTop: ta?.top ?? -1,
          taH: ta?.height ?? 0,
          taBottom: ta?.bottom ?? 9999,
          sendTop: sendBtn?.top ?? -1,
          sendH: sendBtn?.height ?? 0,
          sendBottom: sendBtn?.bottom ?? 9999,
        };
      })()`)) as Record<string, number>;
      expect(longLayout.innerH).toBeLessThanOrEqual(HOST_MAX_H);
      expect(longLayout.rootH).toBeLessThanOrEqual(longLayout.innerH + 1);
      expect(longLayout.headTop).toBeGreaterThanOrEqual(0);
      expect(longLayout.headH).toBeGreaterThan(0);
      expect(longLayout.composerH).toBeGreaterThan(0);
      expect(longLayout.composerTop).toBeGreaterThanOrEqual(longLayout.headBottom);
      expect(longLayout.composerBottom).toBeLessThanOrEqual(longLayout.innerH + 1);
      expect(longLayout.taH).toBeGreaterThan(0);
      expect(longLayout.taTop).toBeGreaterThanOrEqual(longLayout.headBottom);
      expect(longLayout.taBottom).toBeLessThanOrEqual(longLayout.innerH + 1);
      expect(longLayout.sendH).toBeGreaterThan(0);
      expect(longLayout.sendTop).toBeGreaterThanOrEqual(longLayout.headBottom);
      expect(longLayout.sendBottom).toBeLessThanOrEqual(longLayout.innerH + 1);
      expect(longLayout.streamH).toBeGreaterThan(100);
      expect(longLayout.streamScrollH).toBeGreaterThan(longLayout.streamClientH);
      expect(longLayout.streamBottom).toBeLessThanOrEqual(longLayout.composerTop + 1);
      await shot("spotlight-long-chat");

      // Multiline composer and slash popover MUST stay fully inside the capped viewport.
      await evaluate('fillTextarea(".chat-textarea","第一行\\n第二行\\n第三行\\n第四行")');
      await delay(80);
      await syncCappedSpotlight();
      expect(
        await evaluate(
          '(() => { const ta = document.querySelector(".chat-textarea")?.getBoundingClientRect(); const btn = document.querySelector(".chat-send-btn")?.getBoundingClientRect(); return Boolean(ta && btn && ta.height > 0 && btn.height > 0 && ta.bottom <= window.innerHeight + 1 && btn.bottom <= window.innerHeight + 1); })()',
        ),
      ).toBe(true);
      await evaluate('fillTextarea(".chat-textarea","/h")');
      await until('!!document.querySelector(".chat-slash-popover")&&document.querySelector(".chat-slash-popover").innerText.includes("/help")');
      await delay(60);
      await syncCappedSpotlight();
      expect(
        await evaluate(
          '(() => { const pop = document.querySelector(".chat-slash-popover")?.getBoundingClientRect(); const ta = document.querySelector(".chat-textarea")?.getBoundingClientRect(); const btn = document.querySelector(".chat-send-btn")?.getBoundingClientRect(); return Boolean(pop && ta && btn && pop.height > 0 && ta.height > 0 && btn.height > 0 && pop.top >= 0 && pop.bottom <= window.innerHeight + 1 && ta.bottom <= window.innerHeight + 1 && btn.bottom <= window.innerHeight + 1); })()',
        ),
      ).toBe(true);
      await evaluate('fillTextarea(".chat-textarea","")');
      await until('!document.querySelector(".chat-slash-popover")');
      await syncCappedSpotlight();

      // Local clear history: clears UI & shrinks back cleanly without calling Hermes delete/reset,
      // keeps old rows hidden across reopen, and shows newer rows arriving after the cutoff.
      await evaluate(`window.__TAURI_INTERNALS__.invoke("hermes_connect",{profile:"u76ae-u5361-u4e18"})`);
      await evaluate(`window.mockBotMessages=[
        {id:"row-10",row_id:10,role:"user",content:"旧问题",created_at:Date.now()-60000},
        {id:"row-11",row_id:11,role:"assistant",content:"旧回答",created_at:Date.now()-50000}
      ]`);
      const opensBeforeSeed = (await evaluate('operations.filter(op=>op==="hermes_bot_chat_open").length')) as number;
      await evaluate('emit("spotlight-shown")');
      await until(`operations.filter(op=>op==="hermes_bot_chat_open").length===${opensBeforeSeed + 1}`);
      await until('document.body.innerText.includes("旧问题")&&document.body.innerText.includes("旧回答")');
      await click('.spot-head-tools button[aria-label="清空当前聊天记录"]');
      await until('!document.querySelector(".spot-stream-wrap")');
      await syncCappedSpotlight();
      expect(await evaluate('operations.includes("hermes_session_delete")')).toBe(false);
      expect(await evaluate('operations.includes("hermes_memory_reset")')).toBe(false);
      expect(await evaluate("boundsLog.at(-1).height")).toBeLessThanOrEqual(140);
      const opensBefore = (await evaluate('operations.filter(op=>op==="hermes_bot_chat_open").length')) as number;
      await evaluate('emit("spotlight-shown")');
      await until(`operations.filter(op=>op==="hermes_bot_chat_open").length===${opensBefore + 1}`);
      await delay(60);
      expect(await evaluate('!document.querySelector(".spot-stream-wrap")')).toBe(true);
      await evaluate(`window.mockBotMessages=[
        {id:"row-10",row_id:10,role:"user",content:"旧问题",created_at:Date.now()-60000},
        {id:"row-11",row_id:11,role:"assistant",content:"旧回答",created_at:Date.now()-50000},
        {id:"row-12",row_id:12,role:"user",content:"新问题",created_at:Date.now()+10000}
      ]`);
      await evaluate('emit("spotlight-shown")');
      await until('document.body.innerText.includes("新问题")');
      expect(await evaluate('document.body.innerText.includes("旧问题")||document.body.innerText.includes("旧回答")')).toBe(false);

      // Disconnecting Hermes in Dashboard immediately returns Spotlight to the guide card.
      await evaluate(`window.__TAURI_INTERNALS__.invoke("hermes_disconnect")`);
      await evaluate(`emit("hermes-event",{type:"connection_changed",connection_state:"disconnected",gateway_state:"stopped",active_profile:null,mcp_bridge_running:false})`);
      await until('document.body.innerText.includes("尚未开启智能体")');

      await resize(320, 320);
      await send("Page.navigate", { url: url + "?window=pet-stage" });
      await until("!!window.toggles && toggles.at(-1)===false");
      await evaluate("window.cursor=null;window.begin=operations.length");
      await until('toggles.at(-1)===true&&operations.slice(begin).filter(op=>op==="pet_pointer").length>3');
      await evaluate("window.cursor=[0.5,0.5]");
      await until("toggles.at(-1)===false");
      expect(await evaluate('!document.querySelector("[role=alert],.stage-notice")')).toBe(true);
      // Right-clicking the desktop pet opens the stage menu without exposing hidden "枫糖" (maple).
      await evaluate(`document.querySelector("canvas").dispatchEvent(new MouseEvent("contextmenu",{clientX:160,clientY:160,bubbles:true,cancelable:true}))`);
      await until('!!document.querySelector(".mesh-menu select[aria-label=角色]")');
      expect(
        await evaluate(
          '(() => { const opts = [...document.querySelector(".mesh-menu select[aria-label=角色]").options].map(o => o.textContent); return opts.includes("皮卡丘") && opts.includes("耿鬼") && !opts.includes("枫糖"); })()',
        ),
      ).toBe(true);
      await evaluate('document.querySelector("canvas").dispatchEvent(new PointerEvent("pointerdown",{button:0,clientX:160,clientY:160,bubbles:true}))');
      await until('!document.querySelector(".mesh-menu")');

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
