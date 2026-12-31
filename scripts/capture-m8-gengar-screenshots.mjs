import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, readFile, mkdir, writeFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import assert from "node:assert/strict";
import { createServer } from "vite";

const output = "bench/m8-gengar-preview";
const profile = await mkdtemp(join(tmpdir(), "m8-chrome-"));
const vite = await createServer({
  server: { host: "127.0.0.1", port: 0, strictPort: false, open: false, hmr: false },
});
const chrome = spawn(
  "/usr/bin/google-chrome",
  [
    "--headless",
    "--no-first-run",
    "--disable-background-networking",
    "--remote-debugging-port=0",
    "--use-gl=angle",
    "--use-angle=swiftshader",
    "--enable-unsafe-swiftshader",
    "--user-data-dir=" + profile,
    "about:blank",
  ],
  { stdio: "ignore" },
);
const errors = { console: [], page: [], webgl: [] };
const pending = new Map();
let socket,
  id = 0;
async function waitFor(fn) {
  const until = Date.now() + 30000;
  while (Date.now() < until) {
    const result = await fn();
    assertClean();
    if (result) return result;
    await delay(90);
  }
  throw Error("Timed out waiting for " + fn);
}
function assertClean() {
  for (const values of Object.values(errors)) if (values.length) throw Error(JSON.stringify(errors));
}
async function connect() {
  const port = await waitFor(async () => {
    if (chrome.exitCode !== null) throw Error("Chrome exited with " + chrome.exitCode);
    return (await readFile(join(profile, "DevToolsActivePort"), "utf8").catch(() => "")).split("\n")[0];
  });
  const page = await waitFor(async () => {
    const list = await (await fetch("http://127.0.0.1:" + port + "/json/list")).json();
    return list.find((item) => item.type === "page");
  });
  socket = new WebSocket(page.webSocketDebuggerUrl);
  socket.onmessage = ({ data }) => {
    const msg = JSON.parse(data);
    if (msg.id) {
      pending.get(msg.id)?.(msg);
      pending.delete(msg.id);
      return;
    }
    const p = msg.params;
    if (msg.method === "Runtime.exceptionThrown")
      errors.page.push(p.exceptionDetails.exception?.description ?? p.exceptionDetails.text);
    if (msg.method === "Runtime.consoleAPICalled" && ["error", "assert"].includes(p.type))
      errors.console.push(p.args.map((a) => a.value ?? a.description));
    if (msg.method === "Log.entryAdded") {
      const { text, level } = p.entry;
      if (/WebGL.*(error|INVALID_|OUT_OF_MEMORY|CONTEXT_LOST)|GL_INVALID|shader error/i.test(text))
        errors.webgl.push(text);
      else if (level === "error") errors.console.push(text);
    }
  };
  await once(socket, "open");
  for (const domain of ["Runtime", "Page", "Log"]) await send(domain + ".enable");
  await send("Emulation.setDeviceMetricsOverride", {
    width: 1440,
    height: 950,
    deviceScaleFactor: 1,
    mobile: false,
  });
}
function send(method, params = {}) {
  const seq = ++id;
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(Error("CDP timeout " + method)), 30000);
    pending.set(seq, (msg) => {
      clearTimeout(timer);
      if (msg.error) reject(Error(JSON.stringify(msg.error)));
      else resolve(msg.result);
    });
    socket.send(JSON.stringify({ id: seq, method, params }));
  });
}
async function evaluate(expression) {
  const res = await send("Runtime.evaluate", {
    expression,
    returnByValue: true,
    awaitPromise: true,
    userGesture: true,
  });
  if (res.exceptionDetails)
    throw Error(res.exceptionDetails.exception?.description ?? res.exceptionDetails.text);
  return res.result.value;
}

async function navigate(query, ready) {
  const url = vite.resolvedUrls.local[0] + query;
  await send("Page.navigate", { url });
  return waitFor(() =>
    evaluate(`location.href===${JSON.stringify(url)}&&document.readyState==='complete'&&(${ready})`),
  );
}
const files = new Map();
async function screenshot(name, clip) {
  const { data } = await send("Page.captureScreenshot", { format: "png", captureBeyondViewport: true, clip });
  const buffer = Buffer.from(data, "base64");
  assert(buffer.length > 4096 && buffer.toString("ascii", 1, 4) === "PNG", "Invalid PNG " + name);
  assert.equal(buffer.readUInt32BE(16), clip?.width ?? 1440);
  assert.equal(buffer.readUInt32BE(20), clip?.height ?? 950);
  files.set(name + ".png", buffer);
}
try {
  await vite.listen();
  await connect();
  const sample = () => evaluate("JSON.parse(document.querySelector('[data-stats]').dataset.stats)");
  await navigate("?window=preview3d&pet=gengar", "document.querySelector('[data-stats]')?.dataset.stats");
  const driver = await evaluate(`(()=>{
    const gl=document.querySelector('canvas').getContext('webgl2');
    const ext=gl.getExtension("WEBGL_debug_renderer_info");
    if(gl.getError())throw Error("HUD WebGL error");
    return gl.getParameter(ext.UNMASKED_RENDERER_WEBGL);
  })()`);
  assert.match(driver, /SwiftShader/i);
  const idle = await waitFor(async () => {
    const s = await sample();
    return s.fps > 0 && s;
  });
  console.log(driver, idle);
  assert.equal(idle.calls, 3);
  assert(idle.triangles >= 16002 && idle.triangles <= 50000);
  assert.equal(await evaluate("document.querySelector('canvas').dataset.pet"), "gengar");
  await screenshot("qa-hud");
  const counts = { gengar: idle.triangles };
  let previous = idle;
  const groups = {
    pikachu: ["quick_attack", "thunderbolt", "thunder_wave"],
    maple: [],
    gengar: ["shadow_ball", "will_o_wisp", "hypnosis_night_shade"],
  };
  // Count actual submissions between clears, including short transients a
  // 750 ms HUD sample could miss. Do not install a production test API.
  await evaluate(`(()=>{
    const gl=document.querySelector("canvas").getContext("webgl2");
    const clear=gl.clear.bind(gl);
    let frame;
    window.samples=[];
    window.sounds=0;
    const start=AudioScheduledSourceNode.prototype.start;
    AudioScheduledSourceNode.prototype.start=function(...args){
      window.sounds++;
      return start.apply(this,args);
    };
    gl.clear=(...args)=>{
      frame={calls:0,triangles:0,time:performance.now()};
      window.samples.push(frame);
      return clear(...args);
    };
    for(const method of ["drawArrays","drawElements"]){
      const draw=gl[method].bind(gl);
      gl[method]=(...args)=>{
        if(frame){
          frame.calls++;
          if(args[0]===gl.TRIANGLES)frame.triangles+=args[method==="drawArrays"?2:1]/3;
        }
        return draw(...args);
      };
    }
  })()`);
  for (const [pet, skills] of Object.entries(groups)) {
    await evaluate(`document.querySelector('[data-choice="${pet}"]').click()`);
    const current = await waitFor(async () => {
      const s = await sample();
      return s.triangles !== previous.triangles && s;
    });
    assert.equal(await evaluate("document.querySelector('canvas').dataset.pet"), pet);
    assert.equal(current.calls, pet === "gengar" ? 3 : 2);
    assert.equal(current.textures, idle.textures);
    assert.equal(current.geometries, current.calls - 1);
    if (pet === "gengar") assert.equal(current.triangles, idle.triangles);
    counts[pet] = current.triangles;
    previous = current;
    console.log("QA switch", pet, current);
    for (const skill of skills) {
      await evaluate(`(()=>{
        const picker=document.querySelector('select[aria-label="技能"]');
        picker.value="${skill}";
        if(!picker.value)throw Error("Missing skill option");
        picker.dispatchEvent(new Event("change",{bubbles:true}));
      })()`);
      await evaluate("window.sounds=0;window.samples=[];document.querySelector('.fire').click()");
      const frames = await waitFor(() =>
        evaluate(`(()=>{
        const frames=window.samples.filter(s=>s.calls>${current.calls});
        return frames.length>1&&window.samples.at(-1)?.calls===${current.calls}&&frames;
      })()`),
      );
      assert(await evaluate("window.sounds>0"), "Web Audio did not start for " + skill);
      const peak = Math.max(...frames.map((s) => s.triangles)),
        calls = Math.max(...frames.map((s) => s.calls));
      const fps = ((frames.length - 1) * 1000) / (frames.at(-1).time - frames[0].time);
      assert(peak > current.triangles && peak <= 50000 && calls <= 12 && fps > 0);
      assert.equal(await evaluate("document.querySelector('canvas').getContext('webgl2').getError()"), 0);
      await waitFor(async () => {
        const s = await sample();
        return (
          s.triangles === current.triangles &&
          s.geometries === current.geometries &&
          s.textures === current.textures
        );
      });
      console.log(skill, { peak, calls, fps: +fps.toFixed(1), frames: frames.length });
    }
  }
  assert.equal(new Set(Object.values(counts)).size, 3);
  for (const name of ["摸头", "喝水", "抓包"]) {
    await evaluate(
      `window.sounds=0;Array.from(document.querySelectorAll("button")).find(b=>b.textContent==="试听${name}").click()`,
    );
    await waitFor(() => evaluate("window.sounds>0"));
  }
  await evaluate(
    `dispatchEvent(new Event("emergency-clear"));document.querySelector('.sound-line input[type=checkbox]').click()`,
  );
  await waitFor(() => evaluate("document.querySelector('.sound-line input[type=range]').disabled"));
  await evaluate("window.sounds=0;document.querySelector('.fire').click()");
  await delay(360);
  assert.equal(await evaluate("window.sounds"), 0);
  await evaluate(
    "dispatchEvent(new Event('emergency-clear'));document.querySelector('.sound-line input[type=checkbox]').click()",
  );
  console.log(
    "Web Audio sources started for all six skills and three interactions, mute suppressed playback",
  );

  for (const [sheet, count] of Object.entries({
    angles: 8,
    silhouette: 1,
    wallpapers: 3,
    expressions: 8,
    "actions-vfx": 20,
    "desktop-sizes": 9,
  })) {
    const rows = JSON.parse(
      await navigate(
        "?window=preview3d&pet=gengar&sheet=" + sheet,
        "document.querySelector('.sheet')?.dataset.results",
      ),
    );
    assert.equal(rows.length, count);
    assert.equal(rows[0].triangles, idle.triangles - (sheet === "silhouette" ? 2 : 0));
    if (sheet === "actions-vfx") assert(rows.slice(12).every((r) => r.calls > idle.calls));
    if (sheet === "desktop-sizes")
      assert.deepEqual(
        rows.map((r) => r.height),
        [160, 200, 240, 200, 250, 300, 240, 300, 360],
      );
    const clip = await evaluate(
      "(()=>{const el=document.querySelector('.sheet');return {x:0,y:0,width:el.offsetWidth,height:el.offsetHeight,scale:1}})()",
    );
    await screenshot(sheet, clip);
    const pets = sheet === "actions-vfx" ? rows.slice(0, 12) : rows;
    console.log(sheet, rows.length, "min pet margin", Math.min(...pets.map((r) => r.margin)), rows.at(-1));
  }
  await send("Emulation.setDeviceMetricsOverride", {
    width: 320,
    height: 320,
    deviceScaleFactor: 1,
    mobile: false,
  });
  await navigate("?window=pet-stage", "!!document.querySelector('.stage canvas')");
  await evaluate(`(async()=>{
    const canvas=document.querySelector("canvas"),gl=canvas.getContext("webgl2");
    const sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms));
    let draws=0,calls=0;
    const draw=gl.drawElements.bind(gl),clear=gl.clear.bind(gl);
    gl.clear=(...args)=>{calls=0;return clear(...args)};
    gl.drawElements=(...args)=>{draws++;calls++;return draw(...args)};
    const update=(actions=[])=>dispatchEvent(new CustomEvent("director-update",{detail:{
      pet_id:"gengar",skill:"shadow_ball",active:null,actions,
      directive:{target_fps_tier:"idle",animation_state:"species_shadow_flicker",expression:"mischievous",bubble_text:null}
    }}));
    await sleep(250);
    update([{kind:"click_through_vfx"}]);
    await sleep(440);
    if(canvas.dataset.pet!=="gengar"||calls!==4)throw Error("Stage director cast failed, calls="+calls);
    dispatchEvent(new Event("emergency-clear"));
    await sleep(190);
    if(calls!==3)throw Error("Emergency clear failed");
    const ext=gl.getExtension("WEBGL_lose_context");
    const wait=name=>new Promise(resolve=>canvas.addEventListener(name,resolve,{once:true}));
    const lost=wait("webglcontextlost");
    ext.loseContext();await lost;await sleep(180);
    draws=0;
    const back=wait("webglcontextrestored");
    ext.restoreContext();await back;await sleep(600);
    if(!draws||calls!==3||gl.isContextLost()||gl.getError()||canvas.dataset.pet!=="gengar"||document.querySelector("[role=alert]"))
      throw Error("Gengar context restore failed");
  })()`);
  console.log("Gengar Stage director, emergency clear and context restore passed");
  for (const skill of Object.values(groups).flat()) {
    await navigate(
      "?window=vfx-overlay&mode=vfx&skill=" + skill,
      "document.querySelector('canvas')?.dataset.skill==='" + skill + "'",
    );
    await delay(430);
    assert.equal(await evaluate("document.querySelector('canvas').getContext('webgl2').getError()"), 0);
  }
  await navigate(
    "?window=vfx-overlay&mode=rest_mask&skill=hypnosis_night_shade",
    "!!document.querySelector('.mask button')",
  );
  await waitFor(() =>
    evaluate("document.querySelector('.mask canvas').hidden&&!!document.querySelector('.mask button')"),
  );
  assertClean();
  await mkdir(output, { recursive: true });
  for (const [name, buffer] of files) await writeFile(join(output, name), buffer);
  console.log("Six overlay routes and rest mask passed", errors);
} finally {
  socket?.close();
  const stopped = once(chrome, "exit");
  if (chrome.exitCode === null && chrome.kill()) await stopped;
  await vite.close();
  await rm(profile, { recursive: true, force: true, maxRetries: 5 });
}
