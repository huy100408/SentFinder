import { useEffect, useRef, useState } from 'react';
import { Square, Volume2 } from 'lucide-react';

// One reply at a time across the panel. Superseding a pending request discards its result.
let stopCurrent: (() => void) | undefined;

export function VoiceButton({ text, generate }: { text: string; generate: (text: string) => Promise<ArrayBuffer> }) {
  const [state, setState] = useState<'idle' | 'loading' | 'playing'>('idle');
  const [error, setError] = useState('');
  const cancel = useRef<(() => void) | undefined>(undefined);
  useEffect(() => () => cancel.current?.(), [text]);

  async function play() {
    if (cancel.current) { cancel.current(); return; }
    stopCurrent?.();
    setError('');
    setState('loading');
    let audio: HTMLAudioElement | undefined;
    let url: string | undefined;
    const stop = () => {
      if (cancel.current !== stop) return;
      cancel.current = undefined;
      if (stopCurrent === stop) stopCurrent = undefined;
      if (audio) { audio.onended = null; audio.onerror = null; audio.pause(); audio.removeAttribute('src'); }
      if (url) URL.revokeObjectURL(url);
      setState('idle');
    };
    stopCurrent = cancel.current = stop;
    try {
      const bytes = await generate(text);
      if (cancel.current !== stop) return;
      url = URL.createObjectURL(new Blob([bytes], { type: 'audio/mpeg' }));
      audio = new Audio(url);
      audio.onended = stop;
      audio.onerror = () => { setError('Could not play this reply.'); stop(); };
      await audio.play();
      if (cancel.current === stop) setState('playing');
    } catch (reason) {
      if (cancel.current !== stop) return;
      setError(typeof reason === 'string' ? reason : reason instanceof Error ? reason.message : 'Could not speak this reply.');
      stop();
    }
  }
  return <div>
    <button type="button" className="lf-btn" onClick={() => void play()} aria-label={state === 'idle' ? 'Speak reply' : state === 'loading' ? 'Cancel speech' : 'Stop speech'}>
      {state === 'idle' ? <Volume2 size={14} aria-hidden /> : <Square size={14} aria-hidden />}
      {state === 'idle' ? 'Speak' : state === 'loading' ? 'Generating… Cancel' : 'Stop'}
    </button>
    {error && <p className="lf-error" role="alert">{error}</p>}
  </div>;
}
