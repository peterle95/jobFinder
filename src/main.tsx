import { createRoot } from 'react-dom/client';
import App, { settingsPreview } from './App';
import './style.css';

const render = () => createRoot(document.getElementById('root')!).render(<App />);
if (import.meta.env.DEV && settingsPreview) void import('./SettingsPreview').then(render);
else render();
