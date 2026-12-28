import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';

import BackupStanding from '@/components/services/BackupStanding';
import { states } from '@/components/ui/Status';
import { standings } from '@/lib/backups';
import type { BackupReport } from '@/types/backups';

const report: BackupReport = {
    standing: 'protected',
    detail: null,
    reason: null,
    last_good_at: '2026-12-28T03:05:00Z',
    last_attempt_at: '2026-12-28T03:05:00Z',
    next_at: '2026-12-29T03:00:00Z',
    notes: [],
};
const text = (shown: Partial<BackupReport>) =>
    renderToStaticMarkup(<BackupStanding report={{ ...report, ...shown }} />).replaceAll(/<[^>]*>/g, ' ');

describe('BackupStanding', () => {
    it('has a word of its own for every verdict', () => {
        expect(standings.filter((standing) => !Object.hasOwn(states, standing))).toEqual([]);
        expect(new Set(standings.map((standing) => states[standing].label)).size).toBe(standings.length);
    });

    it('says how much of a partial backup there is, and why', () => {
        const shown = text({ standing: 'partial', detail: '1 of 2 copies', reason: 'b2: no answer' });
        expect(shown).toContain('Partial: 1 of 2 copies');
        expect(shown).toContain('b2: no answer');
    });

    it('promises no backup where none is coming', () => {
        const shown = text({ standing: 'idle', next_at: null, last_good_at: null });
        expect(shown).toContain('None planned');
        expect(shown).toContain('None yet');
        expect(shown).toContain('nothing is due');
    });
});
