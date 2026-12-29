import React from 'react';
import ReactDOM from 'react-dom/client';
import { App } from './App.js';
import './theme.css';

const panel = location.hash.match(/^#studio-(browser|changes|search|chat)$/)?.[1];
const Detached = React.lazy(() => import('./components/workbench/Detached.js').then(m => ({default:m.Detached})));
ReactDOM.createRoot(document.getElementById('root') as HTMLElement).render(
  <React.StrictMode>
    {panel ? <React.Suspense fallback={null}><Detached panel={panel}/></React.Suspense> : <App />}
  </React.StrictMode>
);
