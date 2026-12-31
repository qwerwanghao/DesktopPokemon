import { triangleGlb } from "./m2-glb-fixture.ts";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, readFile, mkdir, writeFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import assert from "node:assert/strict";
import { createServer } from "vite";

const output = "bench/m2-pikachu-preview";
const profile = await mkdtemp(join(tmpdir(), "m2-chrome-"));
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
  const res = await send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true });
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
  const hud = await navigate("?window=preview3d", "document.querySelector('[data-stats]')?.dataset.stats");
  assert(hud);
  const stats = await waitFor(() =>
    evaluate(
      "JSON.parse(document.querySelector('[data-stats]').dataset.stats).fps>0 && JSON.parse(document.querySelector('[data-stats]').dataset.stats)",
    ),
  );
  const driver = await evaluate(`(()=>{
    const gl=document.querySelector('canvas').getContext('webgl2');
    if(gl.getError())throw Error('HUD WebGL error');
    return gl.getParameter(gl.getExtension('WEBGL_debug_renderer_info').UNMASKED_RENDERER_WEBGL);
  })()`);
  assert.match(driver, /SwiftShader/i);
  assert(stats.triangles >= 8000 && stats.triangles <= 50000 && stats.calls > 0 && stats.calls <= 12);
  assert(stats.textures >= 2 && stats.geometries >= 1);
  console.log(driver, stats);
  assert.equal(await evaluate("document.querySelector('canvas').dataset.pet"), "pikachu");
  await screenshot("qa-hud");
  // Require the actual GPU submission to change and return, in addition to the label.
  const counts = { pikachu: stats.triangles };
  for (const pet of ["maple", "pikachu"]) {
    await evaluate(`document.querySelector('[data-choice="${pet}"]').click()`);
    const current = await waitFor(() =>
      evaluate(`(()=>{
      const next=JSON.parse(document.querySelector('[data-stats]').dataset.stats);
      return document.querySelector('canvas').dataset.pet==='${pet}' &&
        (next.triangles===${stats.triangles})===${pet === "pikachu"} && next;
    })()`),
    );
    assert.equal(current.textures, stats.textures);
    assert.equal(current.geometries, stats.geometries);
    assert.equal(current.calls, stats.calls);
    counts[pet] = current.triangles;
    console.log("QA switch", pet, current);
  }
  // Exercise the same file input as a user, including an embedded texture.
  const png = await evaluate(`(()=>{
    const canvas=document.createElement("canvas");
    canvas.width=canvas.height=2;
    const c=canvas.getContext("2d");
    c.fillStyle="#e47515";c.fillRect(0,0,2,2);
    return canvas.toDataURL().split(",")[1];
  })()`);
  const glb = triangleGlb({ image: Buffer.from(png, "base64") });
  const pick = (bytes) =>
    evaluate(`(()=>{
    const input=document.querySelector('input[type="file"]');
    const data=new DataTransfer();
    data.items.add(new File([new Uint8Array([${Array.from(new Uint8Array(bytes))}])],"test.glb"));
    input.files=data.files;
    input.dispatchEvent(new Event("change",{bubbles:true}));
  })()`);
  const sample = () => evaluate("JSON.parse(document.querySelector('[data-stats]').dataset.stats)");
  await pick(glb);
  const external = await waitFor(async () => {
    const next = await sample();
    return next.triangles === 1 && next;
  });
  assert(external.textures > 0 && external.calls === 1);
  assert.match(await evaluate("document.querySelector('.pack-panel [role=status]').textContent"), /idle/);
  await pick(glb.slice(0, 18));
  await waitFor(() =>
    evaluate("document.querySelector('.pack-panel [role=alert]')?.textContent.includes('保留')"),
  );
  assert.equal(await evaluate("document.querySelector('canvas').dataset.pet"), "glb");
  await evaluate("document.querySelector('.fire').click()");
  await waitFor(async () => (await sample()).calls > 1);
  await waitFor(async () => (await sample()).triangles === 1);
  await evaluate("document.querySelector('[data-choice=pikachu]').click()");
  const restored = await waitFor(async () => {
    const next = await sample();
    return next.triangles === counts.pikachu && next;
  });
  assert.equal(restored.textures, stats.textures);
  assert.equal(restored.geometries, stats.geometries);
  console.log("QA GLB, corrupt replacement rejected, VFX and builtin restored", external, restored);
  for (const [sheet, count] of Object.entries({
    angles: 8,
    silhouette: 1,
    wallpapers: 3,
    expressions: 8,
    "actions-vfx": 16,
    "desktop-sizes": 9,
  })) {
    const rows = JSON.parse(
      await navigate("?window=preview3d&sheet=" + sheet, "document.querySelector('.sheet')?.dataset.results"),
    );
    assert.equal(rows.length, count);
    assert.equal(rows[0].triangles, counts.pikachu);
    if (sheet === "desktop-sizes")
      console.log(
        "Measured heights",
        rows.map((r) => r.height),
      );
    if (sheet === "actions-vfx") {
      console.log("VFX samples", rows.slice(-4));
      assert(rows.slice(-4).every((r) => r.calls > rows[0].calls));
    }
    const clip = await evaluate(`(()=>{
      const el=document.querySelector('.sheet');
      return {x:0,y:0,width:el.offsetWidth,height:el.offsetHeight,scale:1};
    })()`);
    await screenshot(sheet, clip);
    console.log(sheet, count, "min margin", Math.min(...rows.map((r) => r.margin)), "px", rows.at(-1));
  }
  await send("Emulation.setDeviceMetricsOverride", {
    width: 320,
    height: 320,
    deviceScaleFactor: 1,
    mobile: false,
  });
  await navigate("?window=pet-stage", "!!document.querySelector('.stage canvas')");
  await evaluate(`(async()=>{
    const canvas=document.querySelector('canvas');
    const gl=canvas.getContext('webgl2');
    const counts=${JSON.stringify(counts)};
    let draws=0,triangles=0;
    const original=gl.drawElements.bind(gl);
    gl.drawElements=(...args)=>{draws++;triangles=args[1]/3;return original(...args)};
    const sleep=ms=>new Promise(r=>setTimeout(r,ms));
    await sleep(320);
    const verify=pet=>{
      if(canvas.dataset.pet!==pet||!draws||gl.getError()||triangles*2!==counts[pet])throw Error("Unexpected Stage render for "+pet);
    };
    const switchTo=async pet=>{
      canvas.dispatchEvent(new MouseEvent('contextmenu',{clientX:innerWidth/2,clientY:innerHeight/2,bubbles:true}));
      await sleep(90);
      const select=document.querySelector('select[aria-label="角色"]');
      select.value=pet;
      select.dispatchEvent(new Event('change',{bubbles:true}));
      await sleep(350);verify(pet);
    };
    verify("pikachu");
    await switchTo("maple");
    dispatchEvent(new Event('stage-hidden'));
    draws=0;
    await sleep(300);
    if(draws)throw Error("Hidden Stage still rendering");
    dispatchEvent(new Event('stage-shown'));
    await sleep(320);
    if(!draws)throw Error("Stage failed to resume");
    const ext=gl.getExtension('WEBGL_lose_context');
    const wait=name=>new Promise(resolve=>canvas.addEventListener(name,resolve,{once:true}));
    const lost=wait('webglcontextlost');
    ext.loseContext();await lost;
    await new Promise(r=>setTimeout(r,150));
    draws=0;
    const back=wait('webglcontextrestored');
    ext.restoreContext();await back;
    await sleep(350);
    verify("maple");
    await switchTo("pikachu");
    const error=gl.getError(),alert=document.querySelector('[role=alert]')?.textContent;
    if(gl.isContextLost()||error||alert)throw Error('Stage restore failed '+[gl.isContextLost(),error,alert]);
    canvas.dispatchEvent(new MouseEvent('contextmenu',{clientX:innerWidth/2,clientY:innerHeight/2,bubbles:true}));
  })()`);
  await waitFor(() => evaluate("!!document.querySelector('.mesh-menu')"));
  // Browser-only IPC fixture. Exercise the menu and director seam independently
  // from native Tauri permissions, which require a separate OS acceptance run.
  await evaluate(`(async()=>{
    const {previewManifest}=await import("/src/engine3d/packManifest.ts");
    const manifest=previewManifest("test.glb");
    const bytes=new Uint8Array([${Array.from(new Uint8Array(glb))}]);
    const json=new TextEncoder().encode(JSON.stringify(manifest));
    const payload=new Uint8Array(4+json.length+bytes.length);
    new DataView(payload.buffer).setUint32(0,json.length,true);
    payload.set(json,4);payload.set(bytes,4+json.length);
    const canvas=document.querySelector("canvas");
    const gl=canvas.getContext("webgl2");
    const draw=gl.drawArrays.bind(gl);
    let submitted=false;
    gl.drawArrays=(...args)=>{if(args[2]===3)submitted=true;return draw(...args)};
    const sleep=ms=>new Promise(r=>setTimeout(r,ms));
    document.querySelector(".mesh-menu").dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}));
    await sleep(100);
    window.isTauri=true;
    window.__TAURI_INTERNALS__={invoke:async(cmd,args)=>{
      if(cmd==="pet_packs_list")return {available:[manifest],rejected:[]};
      if(cmd==="pet_pack_load_glb"&&args.packId===manifest.pack_id)return payload.buffer;
      if(cmd==="spike_telemetry"||cmd==="director_behavior_event")return;
      throw Error("Unexpected test call "+cmd);
    }};
    canvas.dispatchEvent(new MouseEvent("contextmenu",{clientX:160,clientY:160,bubbles:true}));
    await sleep(150);
    const select=document.querySelector('select[aria-label="角色"]');
    const choose=id=>{select.value=id;select.dispatchEvent(new Event("change",{bubbles:true}))};
    choose("glb:"+manifest.pack_id);
    for(let i=0;i<50&&!submitted;i++)await sleep(100);
    if(!submitted||canvas.dataset.pet!=="glb")throw Error("GLB menu failed "+document.body.innerText);
    dispatchEvent(new CustomEvent("director-update",{detail:{
      pet_id:"maple",active:null,actions:[],directive:{target_fps_tier:"idle",animation_state:"idle",expression:"content",bubble_text:null}
    }}));
    await sleep(120);
    if(canvas.dataset.pet!=="glb")throw Error("Director replaced external rig");
    choose("maple");await sleep(200);
    if(canvas.dataset.pet!=="maple"||gl.getError())throw Error("Builtin restore failed");
    delete window.isTauri;delete window.__TAURI_INTERNALS__;
  })()`);
  console.log("Stage GLB menu, director override and builtin restore passed with simulated IPC");
  assertClean();
  await mkdir(output, { recursive: true });
  for (const [name, buffer] of files) await writeFile(join(output, name), buffer);
  console.log(
    "Stage switched pikachu → maple, hidden and resumed, context restored on maple, switched back to pikachu.",
    errors,
  );
} finally {
  socket?.close();
  const stopped = once(chrome, "exit");
  if (chrome.exitCode === null && chrome.kill()) await stopped;
  await vite.close();
  await rm(profile, { recursive: true, force: true, maxRetries: 5 });
}
