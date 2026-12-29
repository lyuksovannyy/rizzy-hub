import { expect, test, vi } from 'vite-plus/test';

import DeployDraftDialog from '@/components/services/compose/DeployDraftDialog';
import PortFindings from '@/components/services/compose/PortFindings';
import type { ServiceTexts } from '@/components/services/useServiceTexts';
import Button from '@/components/ui/Button';
import { elementsIn } from '@/test/stage';
import type { PortFinding } from '@/types/ports';

const taken = { severity: 'error', message: 'Port 80 on home belongs to the proxy.' } as PortFinding;
const doubt = { severity: 'warning', message: 'Port 500 on home may need root.' } as PortFinding;

test('a deploy says which ports of the draft the hub will refuse, and can be tried all the same', () => {
    const parts = (ports: PortFinding[]) =>
        elementsIn(
            DeployDraftDialog({
                open: true,
                texts: { saving: false, opening: false, conflict: false } as ServiceTexts,
                blank: false,
                ports,
                onClose: vi.fn(),
                onDeploy: vi.fn(),
                onRefused: vi.fn(),
            }),
        );
    const said = (ports: PortFinding[]) => parts(ports).find(({ type }) => type === PortFindings)!.props.findings;

    expect(said([doubt, taken])).toEqual([taken]);
    expect(said([doubt])).toEqual([]);
    const save = parts([taken]).find(({ type, props }) => type === Button && props.children === 'Save and deploy')!;
    expect(save.props).toMatchObject({ disabled: false, reason: null });
});
