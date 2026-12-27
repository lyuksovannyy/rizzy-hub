import { expect, test } from 'vitest';

import {
    disconnectRequest,
    isWireable,
    limitQuestion,
    noteOf,
    shownState,
    whoGetsIn,
} from '@/components/sso/connections';
import type { Connection } from '@/types/sso';

const line = (change: Partial<Connection>): Connection => ({
    target: 'app:1',
    kind: 'app',
    name: 'Grafana',
    app: 'grafana',
    icon: null,
    color: null,
    service: '1',
    state: 'wired',
    connected: true,
    attached: true,
    off: false,
    authentik: '2',
    group: 'rizzy-grafana',
    group_url: null,
    wired_at: null,
    problem: null,
    blocked: null,
    wiring: '3',
    ...change,
});

test('something wired with a problem is not shown as fine', () => {
    expect(shownState(line({}))).toBe('wired');
    expect(shownState(line({ problem: 'Everyone may sign in.' }))).toBe('needs-attention');
    expect(shownState(line({ state: 'failed', problem: 'No answer' }))).toBe('failed');
});

test('a problem goes before the reason it is blocked, and neither shows while it is wired', () => {
    expect(noteOf(line({ problem: 'No answer', blocked: 'Another Authentik' }))).toBe('No answer');
    expect(noteOf(line({ state: 'not_wired', blocked: 'No name' }))).toBe('No name');
    expect(noteOf(line({ state: 'wiring', problem: 'No answer' }))).toBeNull();
    expect(noteOf(line({ state: 'waiting_for_authentik', blocked: 'Set up Authentik first.' }))).toBeNull();
});

test('wiring everything leaves alone what was disconnected or is blocked', () => {
    expect(isWireable(line({ state: 'not_wired' }))).toBe(true);
    expect(isWireable(line({ state: 'not_wired', off: true }))).toBe(false);
    expect(isWireable(line({ state: 'failed', blocked: 'Set up Authentik first.' }))).toBe(false);
    expect(isWireable(line({}))).toBe(false);
});

test('something open to everyone is said to be, and is limited only after a question', () => {
    const open = line({ group: null, problem: 'Anyone gets in.' });
    expect(whoGetsIn([line({})])).toMatch(/^Each lets only the members/);
    expect(whoGetsIn([line({}), open])).toMatch(/^One lets in everyone/);
    expect(whoGetsIn([open, open])).toMatch(/^2 let in everyone/);
    expect(limitQuestion(open)).toContain('Limit Grafana to a group?');
    expect(limitQuestion(line({}))).toBeUndefined();
    expect(limitQuestion(line({ state: 'not_wired', connected: false, group: null }))).toBeUndefined();
    expect(isWireable(open)).toBe(false);
});

test('each kind is disconnected where it is connected', () => {
    expect(disconnectRequest(line({}))?.url).toBe('/services/1/sign-in');
    expect(disconnectRequest(line({ kind: 'panel' }))?.url).toBe('/sso-wirings/3');
    expect(disconnectRequest(line({ kind: 'guard', target: 'guard:9' }))).toEqual({
        method: 'put',
        url: '/service-domains/9/guard',
    });
    expect(disconnectRequest(line({ attached: false }))).toBeNull();
});
