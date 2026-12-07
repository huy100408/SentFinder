// About / privacy panel for the iPhone companion.
// App Review requires the privacy policy to be reachable inside the app (Guideline 5.1.1) and
// developer contact info to be visible (1.2). The text is bundled so it works offline and
// needs no link-opening plugin; it mirrors site/privacy.html — keep the two in sync.

export const SUPPORT_EMAIL = "huy73213@gmail.com";
export const PRIVACY_URL = "https://huy100408.github.io/SentFinder/privacy.html";
export const SUPPORT_URL = "https://huy100408.github.io/SentFinder/support.html";

export function About({ close }: { close: () => void }) {
  return <section className="sf-phone-about" aria-labelledby="sf-about-title">
    <div className="sf-phone-about-head">
      <h2 id="sf-about-title">About SentFinder</h2>
      <button className="sf-btn" onClick={close}>Done</button>
    </div>

    <p>SentFinder is the iPhone companion for SentFinder on Mac and Windows. It joins a private workspace
      hosted on your own computer so you can follow your coding agents, answer approvals and send controls.</p>

    <h3>Privacy</h3>
    <p><strong>The developer of SentFinder does not collect any data.</strong> There is no account, no
      SentFinder server, no analytics, no advertising and no tracking.</p>
    <ul>
      <li>Workspace messages, tasks, approvals and settings are stored only on the devices that joined the workspace.</li>
      <li>Devices connect directly and end-to-end encrypted. If they can't reach each other, encrypted traffic may pass
        through a public relay, which cannot read it but sees device IP addresses.</li>
      <li>Camera is used only to scan the invite QR code. Images are not stored or sent.</li>
      <li>Local Network is used only to find your other devices on the same Wi-Fi.</li>
      <li>Notifications are generated on this iPhone; no push service is used.</li>
      <li>Coding agents on your computers talk to their own providers under their own terms. This app does not send
        your data to any AI service.</li>
      <li>Deleting the app deletes all of its data from this iPhone.</li>
    </ul>
    <p className="sf-phone-about-url">Full policy: <span>{PRIVACY_URL}</span></p>

    <h3>Support</h3>
    <p>Questions or problems: <span className="sf-phone-about-url">{SUPPORT_EMAIL}</span></p>
    <p className="sf-phone-about-url">Help: <span>{SUPPORT_URL}</span></p>
    <p className="sf-phone-about-fine">Made by Brian Nguyen Thai Huy, Ho Chi Minh City. Open source under the MIT license.</p>
  </section>;
}
