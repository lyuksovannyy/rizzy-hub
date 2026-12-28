import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, expect, test, vi } from 'vite-plus/test';

import CodeEditor from './CodeEditor';
import ResizeHandle from './ResizeHandle';

vi.mock('@inertiajs/react', () => ({ usePage: () => ({ props: { auth: { id: 'egor' } } }) }));

afterEach(() => vi.unstubAllGlobals());

const usual = { label: 'Compose file', lines: 18, lineHeight: 19, onToggle: () => {} };

/** Runs a component once with its hooks and gives back what it drew, handlers included. */
function drawn<P>(component: (props: P) => React.JSX.Element, props: P): React.JSX.Element {
    let element!: React.JSX.Element;
    function Probe() {
        element = component(props);

        return null;
    }
    renderToStaticMarkup(<Probe />);

    return element;
}

test('the handle tells its height and its limits without being seen', () => {
    const html = renderToStaticMarkup(<ResizeHandle {...usual} onResize={() => {}} onReset={() => {}} />);

    for (const part of [
        'role="separator"',
        'aria-orientation="horizontal"',
        'aria-label="Height of Compose file"',
        'aria-valuenow="18"',
        'aria-valuemin="4"',
        'aria-valuemax="60"',
        'aria-valuetext="18 lines"',
        'tabindex="0"',
    ]) {
        expect(html).toContain(part);
    }
});

test('the handle follows the pointer only while it is held, and a double click resets', () => {
    const [onResize, onReset, setPointerCapture] = [vi.fn(), vi.fn(), vi.fn()];
    const { props } = drawn(ResizeHandle, { ...usual, onResize, onReset });
    const press = (button: number) =>
        props.onPointerDown({ button, clientY: 100, pointerId: 7, currentTarget: { setPointerCapture } });

    props.onPointerMove({ clientY: 138 });
    press(2);
    props.onPointerMove({ clientY: 138 });
    expect(onResize).not.toHaveBeenCalled();

    press(0);
    expect(setPointerCapture).toHaveBeenCalledWith(7);
    props.onPointerMove({ clientY: 138 });
    expect(onResize).toHaveBeenLastCalledWith(20);
    props.onPointerUp();
    props.onPointerMove({ clientY: 500 });
    expect(onResize).toHaveBeenCalledTimes(1);

    props.onDoubleClick();
    expect(onReset).toHaveBeenCalledTimes(1);
});

test('a press that hardly moves is a click, which shows the whole text or the usual height', () => {
    const [onResize, onToggle] = [vi.fn(), vi.fn()];
    const { props } = drawn(ResizeHandle, { ...usual, onResize, onReset: () => {}, onToggle });
    const press = () =>
        props.onPointerDown({ button: 0, clientY: 100, currentTarget: { setPointerCapture: () => {} } });

    press();
    props.onPointerMove({ clientY: 102 });
    props.onPointerUp();
    expect(onToggle).toHaveBeenCalledTimes(1);
    expect(onResize).not.toHaveBeenCalled();

    press();
    props.onPointerMove({ clientY: 157 });
    props.onPointerMove({ clientY: 100 });
    props.onPointerUp();
    // A touch that became a scroll.
    press();
    props.onLostPointerCapture();
    expect(onToggle).toHaveBeenCalledTimes(1);
});

test('arrow and Page keys move the handle, shortcuts of the browser do not', () => {
    vi.stubGlobal('requestAnimationFrame', vi.fn());
    const [onResize, preventDefault] = [vi.fn(), vi.fn()];
    const { props } = drawn(ResizeHandle, { ...usual, onResize, onReset: () => {} });
    const press = (key: string, ctrlKey = false) => props.onKeyDown({ key, ctrlKey, preventDefault });

    press('ArrowDown', true);
    press('Tab');
    expect(preventDefault).not.toHaveBeenCalled();
    press('ArrowDown');
    press('PageUp');
    expect(onResize.mock.calls).toEqual([[19], [13]]);
    expect(preventDefault).toHaveBeenCalledTimes(2);
});

test('the height is remembered per account and field, until it is reset', () => {
    const kept = new Map<string, string>();
    vi.stubGlobal('window', {
        localStorage: {
            getItem: (key: string) => kept.get(key) ?? null,
            setItem: (key: string, value: string) => kept.set(key, value),
            removeItem: (key: string) => kept.delete(key),
        },
    });
    const handle = () => {
        const { children } = drawn(CodeEditor, { label: 'Compose file', rows: 18, sizeKey: 'compose' }).props;

        return children.find((child: React.JSX.Element) => child.type === ResizeHandle).props;
    };

    expect(handle().lines).toBe(18);
    handle().onResize(24);
    expect([...kept]).toEqual([['rizzy:editor:v1:egor:compose', '24']]);
    expect(handle().lines).toBe(24);
    handle().onReset();
    expect(kept.size).toBe(0);
    expect(handle().lines).toBe(18);
    // An empty text is as low as a field gets.
    handle().onToggle();
    expect(handle().lines).toBe(4);
    handle().onToggle();
    expect(handle().lines).toBe(18);
});
