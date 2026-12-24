import '../css/app.css';
import { createInertiaApp, router } from '@inertiajs/react';

import { PanelShell } from '@/layouts/AppLayout';

void createInertiaApp({
    serverHead: true,
    title: (title) => title,
    progress: false,
    // One shell for every signed-in page, kept across visits.
    layout: (page: string) => (page.startsWith('auth/') || page === 'Error' ? null : PanelShell),
});

if (import.meta.env.DEV && typeof document !== 'undefined') {
    document.addEventListener('laravel:restarted', (event) => {
        event.preventDefault();
        router.reload();
    });
}
