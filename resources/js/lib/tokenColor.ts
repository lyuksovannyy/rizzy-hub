let probe: CanvasRenderingContext2D | null = null;

/**
 * Colour tokens painted over each other, as one hex value, for libraries that draw by themselves:
 * the tokens are `color-mix()` strings with see-through parts, which only the browser can resolve.
 */
export function tokenColor(...tokens: string[]): string {
    probe ??= document.createElement('canvas').getContext('2d', { willReadFrequently: true })!;
    const element = document.createElement('span');
    document.documentElement.append(element);
    probe.clearRect(0, 0, 1, 1);
    for (const token of tokens) {
        element.style.color = `var(${token})`;
        probe.fillStyle = getComputedStyle(element).color;
        probe.fillRect(0, 0, 1, 1);
    }
    element.remove();
    const [r, g, b] = probe.getImageData(0, 0, 1, 1).data;

    return `#${[r, g, b].map((part) => part.toString(16).padStart(2, '0')).join('')}`;
}
