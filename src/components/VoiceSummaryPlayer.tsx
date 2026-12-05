import { useEffect, useRef, useState } from 'react';
import { isTauri } from '../lib/api';
import { audioUrl, pollVoiceSummary } from '../lib/voiceSummary';

/** Lives outside the Lil Finder panel so closing or switching panels doesn't stop summaries. */
export function VoiceSummaryPlayer({ workspaces, notify }: { workspaces: string[]; notify: (text: string, kind: 'error') => void }) {
  const ids = useRef(workspaces);
  useEffect(() => { ids.current = workspaces; }, [workspaces]);
  const [media, setMedia] = useState<{ url: string; text: string; pending: boolean } | null>(null);
  const current = useRef<HTMLAudioElement | null>(null);
  const occupied = useRef(false);
  useEffect(() => {
    if (!isTauri()) return;
    let disposed = false;
    let polling = false;
    let offset = 0;
    const lastError = new Map<string, string>();
    function report(id: string, error: string) {
      if (disposed || lastError.get(id) === error) return;
      lastError.set(id, error); notify(error, 'error');
    }
    async function tick() {
      if (disposed || polling || occupied.current) return;
      polling = true;
      const list = ids.current;
      try {
        for (let n = 0; n < list.length && !disposed; n++) {
          const index = offset % list.length;
          const id = list[index]; offset = index + 1;
          try {
            const note = await pollVoiceSummary(id);
            if (disposed) return;
            if (note?.audio_error) report(id, note.audio_error);
            else lastError.delete(id);
            if (!note?.audio) continue;
            const url = audioUrl(note.audio);
            occupied.current = true;
            setMedia({ url, text: note.text, pending: false });
            return;
          } catch (e) { report(id, e instanceof Error ? e.message : String(e)); }
        }
      } finally { polling = false; }
    }
    // StrictMode can tear down the first effect before mount settles. Don't claim a note from it.
    const first = window.setTimeout(() => void tick(), 0);
    const timer = window.setInterval(() => void tick(), 2600);
    return () => { disposed = true; window.clearTimeout(first); window.clearInterval(timer); };
  }, [notify]);
  const url = media?.url;
  useEffect(() => {
    if (!url) return;
    let disposed = false;
    const audio = current.current;
    if (audio) void audio.play().catch(() => {
      if (!disposed) setMedia((m) => m?.url === url ? { ...m, pending: true } : m);
    });
    return () => { disposed = true; audio?.pause(); URL.revokeObjectURL(url); };
  }, [url]);
  function finish() { occupied.current = false; setMedia(null); }
  return media && <div className="sf-voice-player" role="region" aria-label="Voice summary playback">
    {media.pending && <p>{media.text}</p>}
    <button className="sf-btn" type="button" onClick={finish}>{media.pending ? 'Dismiss voice summary' : 'Stop voice summary'}</button>
    <audio ref={current} src={media.url} controls={media.pending} aria-label="Lil Finder voice summary" onEnded={finish} onError={() => { notify('Could not play Lil Finder voice summary.', 'error'); finish(); }} />
  </div>;
}
