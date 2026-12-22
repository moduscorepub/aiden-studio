// The percentage counter: one right-aligned span per whole percent, shown during the interval
// where round(100 * t / 2000) (halves up) equals that number. Each span's opacity is a step
// function animated with the Web Animations API, so `shot --at MS` seeks every state exactly.
const count = document.getElementById('count');
const TOTAL = 2000;

for (let k = 0; k <= 100; k++) {
	const span = document.createElement('span');
	span.className = 'num';
	span.textContent = `${k}%`;
	count.appendChild(span);

	const start = (k - 0.5) / 100;
	const end = (k + 0.5) / 100;
	const frames = [];
	if (start > 0) frames.push({ offset: 0, opacity: 0, easing: 'steps(1, end)' });
	if (end < 1) {
		frames.push({ offset: Math.max(0, start), opacity: 1, easing: 'steps(1, end)' });
		frames.push({ offset: end, opacity: 0, easing: 'linear' });
	} else {
		frames.push({ offset: Math.max(0, start), opacity: 1, easing: 'linear' });
		frames.push({ offset: 1, opacity: 1, easing: 'linear' });
	}
	span.animate(frames, { duration: TOTAL, fill: 'both' });
}
