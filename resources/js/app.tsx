import '../css/app.css';
import { createInertiaApp, router } from '@inertiajs/react';

import { applyAppearance, readAppearance } from '@/lib/appearance';

void createInertiaApp({
    serverHead: true,
    title: (title) => (title ? `${title} · Rizzy Hub` : 'Rizzy Hub'),
    progress: {
        color: 'var(--accent)',
    },
});

if (import.meta.env.DEV && typeof document !== 'undefined') {
    document.addEventListener('laravel:restarted', (event) => {
        event.preventDefault();
        router.reload();
    });
}

if (typeof document !== 'undefined') {
    applyAppearance(readAppearance());
}
