import { useEffect, useRef, useState } from "react";
import * as ipc from "../../ipc";
import { PushToTalk } from "./ptt";
import "./spotlight.css";

const decisions = [
  ["approve_once", "单次批准"],
  ["approve_rule", "加入白名单规则"],
  ["reject", "拒绝"],
] as const;

export function ApprovalCard({
  prompt,
  choose,
}: {
  prompt: ipc.ApprovalPrompt;
  choose: (action: ipc.Approval) => void;
}) {
  return (
    <section className="spot-card approval">
      <strong>需要批准 · L2</strong>
      <p>
        {prompt.source} / {prompt.principal} 请求调用 <b>{prompt.tool_id}</b>
      </p>
      <pre>{JSON.stringify(prompt.argument_summary, null, 2)}</pre>
      <small>授权范围 · {prompt.target_scope}</small>
      <p>{prompt.risk_explanation}</p>
      <div className="spot-actions">
        {decisions.map(([action, label]) => (
          <button key={action} type="button" onClick={() => choose(action)}>
            {label}
          </button>
        ))}
      </div>
    </section>
  );
}

type Finished = Extract<ipc.Reply, { kind: "finished" }>;
function responseText(reply: Finished) {
  const out = reply.output;
  if (out && typeof out === "object" && "text" in out && typeof out.text === "string") return out.text;
  return reply.message;
}
export function ResultCard({
  reply,
  status,
  speaking,
  speak,
}: {
  reply: Finished;
  status: ipc.VoiceStatus | null;
  speaking: boolean;
  speak: (text: string) => void;
}) {
  const text = responseText(reply);
  return (
    <section className="spot-card">
      <div className="spot-actions">
        <small>{reply.status}</small>
        {reply.verification_class && <code>{reply.verification_class}</code>}
        <button type="button" disabled={status?.tts !== "Ready" && !speaking} onClick={() => speak(text)}>
          {speaking
            ? "停止朗读"
            : status?.tts === "Ready"
              ? "朗读"
              : status?.tts === "Disabled"
                ? "朗读已关闭"
                : "朗读未配置"}
        </button>
      </div>
      {reply.fallback_notice && <p className="notice">{reply.fallback_notice}</p>}
      <p>{text}</p>
      {reply.output != null && text === reply.message && <pre>{JSON.stringify(reply.output, null, 2)}</pre>}
      {reply.evidence && <small>核验依据 · {reply.evidence}</small>}
    </section>
  );
}

export function Spotlight() {
  const [input, setInput] = useState("");
  const [reply, setReply] = useState<ipc.Reply | null>(null);
  const [voice, setVoice] = useState<ipc.VoiceStatus | null>(null);
  const [level, setLevel] = useState<number | null>(null);
  const [busy, setBusy] = useState("");
  const [speaking, setSpeaking] = useState(false);
  const [error, setError] = useState("");
  const bar = useRef<HTMLDivElement>(null);
  const field = useRef<HTMLInputElement>(null);
  const generation = useRef(0);
  const speechGen = useRef(0);
  const ptt = useRef<PushToTalk | null>(null);
  const pending = reply?.kind === "awaiting_permission";
  const fail = (e: unknown) => setError(e instanceof Error ? e.message : String(e));
  const reset = () => {
    generation.current++;
    speechGen.current++;
    ptt.current?.release(false);
    setReply(null);
    setBusy("");
    setSpeaking(false);
    setError("");
  };
  function cancel() {
    reset();
    void ipc.cancelRun().catch(fail);
    void ipc.ttsStop().catch(fail);
  }
  useEffect(() => {
    const show = () => {
      field.current?.focus();
      void ipc.voiceStatus().then(setVoice).catch(fail);
    };
    const close = () => {
      cancel();
      void ipc.hideSpotlight().catch(fail);
    };
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") close();
    };
    const up = () => ptt.current?.release();
    const abort = () => ptt.current?.release(false);
    const hidden = () => {
      if (document.hidden) abort();
    };
    ptt.current = new PushToTalk(
      setLevel,
      async (pcm) => {
        const id = ++generation.current;
        setBusy("正在识别");
        try {
          const transcript = await ipc.transcribePttPcm(pcm);
          if (id !== generation.current) return;
          if (!transcript) throw Error("语音识别未配置");
          setInput(transcript);
          field.current?.focus();
        } catch (e) {
          if (id === generation.current) fail(e);
        } finally {
          if (id === generation.current) setBusy("");
        }
      },
      fail,
    );
    const observe = new ResizeObserver(() => {
      if (bar.current) void ipc.spotlightHeight(bar.current.getBoundingClientRect().height).catch(fail);
    });
    observe.observe(bar.current!);
    const shown = ipc.onHost("spotlight", "spotlight-shown", show);
    const emergency = ipc.onHost("spotlight", "spotlight-emergency", reset);
    window.addEventListener("keydown", key);
    window.addEventListener("blur", close);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", abort);
    document.addEventListener("visibilitychange", hidden);
    show();
    return () => {
      abort();
      shown();
      emergency();
      observe.disconnect();
      window.removeEventListener("keydown", key);
      window.removeEventListener("blur", close);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", abort);
      document.removeEventListener("visibilitychange", hidden);
    };
  }, []);
  async function run(task: () => Promise<ipc.Reply | null>) {
    const id = ++generation.current;
    setReply(null);
    setError("");
    setBusy("正在处理");
    try {
      const result = await task();
      if (generation.current !== id) return;
      if (!result) throw Error("浏览器预览未连接桌面服务");
      setReply(result);
    } catch (e) {
      if (generation.current === id) fail(e);
    } finally {
      if (generation.current === id) setBusy("");
    }
  }
  async function speak(text: string) {
    const id = ++speechGen.current;
    setError("");
    setSpeaking(!speaking);
    try {
      if (speaking) await ipc.ttsStop();
      else await ipc.ttsSpeak(text);
    } catch (e) {
      if (speechGen.current === id) fail(e);
    } finally {
      if (speechGen.current === id) setSpeaking(false);
    }
  }
  function hold() {
    if (busy || pending || speaking || level !== null) return;
    setError("");
    setReply(null);
    if (voice?.asr !== "Ready") {
      setError("语音识别未配置，请在主控面板设置 Whisper 端点");
      return;
    }
    void ptt.current?.start();
  }
  return (
    <div className="spotlight" ref={bar}>
      <form
        className="spot-bar"
        onSubmit={(e) => {
          e.preventDefault();
          if (input.trim() && !busy && !pending && level === null && !speaking)
            void run(() => ipc.submitPrompt(input.trim()));
        }}
      >
        <span aria-hidden="true" className="spot-mark">
          ✦
        </span>
        <input
          aria-label="快捷对话"
          ref={field}
          value={input}
          placeholder="问点什么，或输入「30 分钟后提醒我喝水」"
          readOnly={!!busy || pending || level !== null}
          onChange={(e) => setInput(e.target.value)}
        />
        {busy || pending ? (
          <button type="button" onClick={cancel}>
            取消
          </button>
        ) : (
          <>
            <button
              type="button"
              className="spot-mic"
              disabled={speaking}
              onPointerDown={(e) => {
                if (e.button === 0) {
                  e.currentTarget.setPointerCapture(e.pointerId);
                  hold();
                }
              }}
              onLostPointerCapture={() => ptt.current?.release(false)}
              onKeyDown={(e) => {
                if ([" ", "Enter"].includes(e.key)) {
                  e.preventDefault();
                  if (!e.repeat) hold();
                }
              }}
              onKeyUp={(e) => {
                if ([" ", "Enter"].includes(e.key)) ptt.current?.release();
              }}
              onBlur={() => ptt.current?.release(false)}
            >
              {level !== null ? "松开识别" : voice?.asr === "Ready" ? "按住说话" : "语音未配置"}
            </button>
            <button
              className="spot-send"
              type="submit"
              disabled={!input.trim() || speaking || level !== null}
            >
              发送
            </button>
          </>
        )}
      </form>
      <div aria-live="polite">
        {busy && <p className="spot-line">{busy}…</p>}
        {level !== null && (
          <p className="spot-line">
            ● 正在录音 <meter min={0} max={1} value={level} /> 最长 30 秒
            {voice?.remote && " · 松开将上传至已配置的远程端点，可能计费"}
          </p>
        )}
        {error && <p className="spot-line notice">{error}</p>}
        {reply?.kind === "deduplicated" && <p className="spot-line">重复请求，未再次执行 · {reply.status}</p>}
        {reply?.kind === "awaiting_permission" && (
          <ApprovalCard
            prompt={reply.prompt}
            choose={(action) => void run(() => ipc.resolveApproval(reply.run_id, action))}
          />
        )}
        {reply?.kind === "finished" && (
          <ResultCard reply={reply} status={voice} speaking={speaking} speak={speak} />
        )}
      </div>
    </div>
  );
}
