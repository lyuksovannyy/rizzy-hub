import { confirm } from '@/lib/confirm';
import { hasDraft } from '@/lib/textDraft';

/** Whether to deploy a service from outside its own page. A draft can't be saved there, so it asks. */
export async function confirmDraft(account: number, service: string): Promise<boolean> {
    if (!hasDraft(account, service)) return true;

    return confirm('This service has a draft in this browser. Deploy the saved file?', {
        action: 'Deploy',
        danger: false,
    });
}

/** Saves what was typed and deploys it; nothing is deployed when the hub refuses the save. */
export async function saveThenDeploy(save: () => Promise<boolean>, deploy: () => void, refused: () => void) {
    if (await save()) deploy();
    else refused();
}
