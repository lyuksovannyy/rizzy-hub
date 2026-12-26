import '../css/app.css';
import { createInertiaApp, router } from '@inertiajs/react';

import { PanelShell } from '@/layouts/AppLayout';
import { keepAddress } from '@/lib/address';

if (typeof window !== 'undefined') keepAddress();

void createInertiaApp({
    serverHead: true,
    title: (title) => title,
    progress: false,
    // One shell for every signed-in page, kept across visits. An error can also meet a guest, or a hub too
    // broken to say who is asking.
    layout: (name, { props }) => (name.startsWith('auth/') || (name === 'Error' && !props.auth) ? null : PanelShell),
});

if (import.meta.env.DEV && typeof document !== 'undefined') {
    document.addEventListener('laravel:restarted', (event) => {
        event.preventDefault();
        router.reload();
    });
}
