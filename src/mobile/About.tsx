// About / privacy sheet for the iPhone companion.
// App Review requires the privacy policy to be reachable inside the app (Guideline 5.1.1) and
// developer contact info to be visible (1.2). The text is bundled so it works offline and
// needs no link-opening plugin; it mirrors site/privacy.html — keep the two in sync.
import { useEffect, useRef } from "react";
import { motion, useDragControls } from "motion/react";
import { Bell, Camera, Database, HardDrive, Lock, Mail, Trash2, Wifi, Bot, Globe } from "lucide-react";
import { spring } from "./ui";

export const SUPPORT_EMAIL = "huy73213@gmail.com";
export const PRIVACY_URL = "https://huy100408.github.io/SentFinder/privacy.html";
export const SUPPORT_URL = "https://huy100408.github.io/SentFinder/support.html";

const POINTS = [
  [Database, "Workspace messages, tasks, approvals and settings are stored only on the devices that joined the workspace."],
  [Lock, "Devices connect directly and end-to-end encrypted. If they can't reach each other, encrypted traffic may pass through a public relay, which cannot read it but sees device IP addresses."],
  [Camera, "Camera is used only to scan the invite QR code. Images are not stored or sent."],
  [Wifi, "Local Network is used only to find your other devices on the same Wi-Fi."],
  [Bell, "Notifications are generated on this iPhone; no push service is used."],
  [Bot, "Coding agents on your computers talk to their own providers under their own terms. This app does not send your data to any AI service."],
  [Trash2, "Deleting the app deletes all of its data from this iPhone."],
] as const;

export function AboutSheet({ close }: { close: () => void }) {
  const drag = useDragControls();
  const done = useRef<HTMLButtonElement>(null);
  useEffect(() => { done.current?.focus(); }, []);
  return <>
    <motion.div className="m-scrim" onClick={close} initial={{ opacity: 0 }} animate={{ opacity: 1 }} exit={{ opacity: 0 }} />
    <motion.section className="m-sheet" role="dialog" aria-modal="true" aria-labelledby="sf-about-title"
      initial={{ y: "100%" }} animate={{ y: 0 }} exit={{ y: "100%" }} transition={spring}
      drag="y" dragListener={false} dragControls={drag} dragConstraints={{ top: 0, bottom: 0 }} dragElastic={{ top: 0, bottom: 0.6 }}
      onDragEnd={(_, info) => { if (info.offset.y > 120 || info.velocity.y > 600) close(); }}
      onKeyDown={(e) => { if (e.key === "Escape") close(); }}>
      <div onPointerDown={(e) => drag.start(e)} style={{ touchAction: "none" }}>
        <div className="m-grabber" aria-hidden="true" />
        <div className="m-sheet-head">
          <h2 id="sf-about-title">About SentFinder</h2>
          <button ref={done} className="m-btn m-plain" onClick={close}>Done</button>
        </div>
      </div>
      <div className="m-sheet-body"><About /></div>
    </motion.section>
  </>;
}

export function About() {
  return <div className="m-about">
    <div className="m-card">
      <p>SentFinder is the iPhone companion for SentFinder on Mac and Windows. It joins a private workspace
        hosted on your own computer so you can follow your coding agents, answer approvals and send controls.</p>
    </div>

    <h3>Privacy</h3>
    <div className="m-card">
      <p><strong>The developer of SentFinder does not collect any data.</strong> There is no account, no
        SentFinder server, no analytics, no advertising and no tracking.</p>
      <ul style={{ marginTop: 12 }}>
        {POINTS.map(([Icon, text]) => <li key={text}><Icon size={17} aria-hidden="true" /><span>{text}</span></li>)}
      </ul>
      <p style={{ marginTop: 12 }}>Full policy: <span className="m-about-url">{PRIVACY_URL}</span></p>
    </div>

    <h3>Support</h3>
    <div className="m-card">
      <ul>
        <li><Mail size={17} aria-hidden="true" /><span>Questions or problems: <span className="m-about-url">{SUPPORT_EMAIL}</span></span></li>
        <li><Globe size={17} aria-hidden="true" /><span>Help: <span className="m-about-url">{SUPPORT_URL}</span></span></li>
        <li><HardDrive size={17} aria-hidden="true" /><span>Open source under the MIT license.</span></li>
      </ul>
    </div>
    <p className="m-about-fine">Made by Brian Nguyen Thai Huy, Ho Chi Minh City.</p>
  </div>;
}
