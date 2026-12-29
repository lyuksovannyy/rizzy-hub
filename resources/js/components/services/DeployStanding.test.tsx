import { renderToStaticMarkup } from 'react-dom/server';
import { expect, test } from 'vite-plus/test';

import DeployStanding, { isAboutPorts } from '@/components/services/DeployStanding';
import type { LatestDeployment } from '@/types/history';
import type { PortFinding } from '@/types/ports';

const message =
    'Port 8080 on home belongs to Blog. Blog is stopped and keeps the port until you change it there or delete Blog. Write 8081:80 under ports of web.';
const latest = {
    action: 'deploy',
    status: 'failed',
    reason: `${message} No container was touched.`,
    created_at: '2026-12-29T08:00:00Z',
} as LatestDeployment;
const finding = { severity: 'error', message } as PortFinding;

test('a taken port is said once: under the text, not above it as well', () => {
    expect(isAboutPorts(latest, [finding])).toBe(true);
    // Another reason, or one that was dealt with since, in a draft too, is said nowhere else.
    expect(isAboutPorts(latest, [])).toBe(false);
    expect(isAboutPorts({ ...latest, reason: 'The image could not be pulled.' }, [finding])).toBe(false);
    expect(isAboutPorts(latest, [{ ...finding, severity: 'warning' }])).toBe(false);
    expect(isAboutPorts(null, [finding])).toBe(false);

    const said = (explained?: string) =>
        renderToStaticMarkup(
            <DeployStanding latest={latest} undeployed explained={explained} onDeployments={() => {}} />,
        );
    expect(said()).toContain('belongs to Blog');
    expect(said('The reason is under the Compose file.')).not.toContain('belongs to Blog');
    expect(said('')).toContain('See its log');
});
