import { useEffect, useMemo, useState } from 'react';
import { failure, gmail, inApp, type Backend, type Status } from './backend';
import { Mail } from './Mail';
import { sampleBackend } from './sample';
import { useTheme } from './theme';
import { UpdateButton, useUpdate } from './update';
import { Welcome } from './Welcome';

export function App() {
  const theme = useTheme();
  const update = useUpdate();
  // Outside the app window there is no Gmail to talk to, so the page always runs on sample mail.
  const [sample, setSample] = useState(!inApp);
  const [status, setStatus] = useState<Status | null>(null);
  const [problem, setProblem] = useState('');
  const backend: Backend = useMemo(() => (sample ? sampleBackend() : gmail), [sample]);

  const refresh = () =>
    gmail.status().then(setStatus, (e) => setProblem(failure(e).message));

  useEffect(() => {
    if (inApp) void refresh();
  }, []);

  if (sample) {
    return (
      <Mail key="sample" backend={backend} email="Sample mail" theme={theme} update={update} onLeave={inApp ? () => setSample(false) : undefined} />
    );
  }
  if (problem) return <main className="alone"><p role="alert">{update.failed ? update.note : problem}</p><UpdateButton update={update} className="quiet" /></main>;
  if (!status) return null;
  if (!status.email) return <Welcome onSignedIn={refresh} onSample={() => setSample(true)} update={update} />;
  return <Mail key={status.email} backend={backend} email={status.email} theme={theme} update={update} onLeave={refresh} />;
}
