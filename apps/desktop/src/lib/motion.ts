// Plays an element's entrance again: the animation its `entering` class has, where the
// element is styled. For an element that stays while what it shows is replaced.
export function enter(element: HTMLElement) {
  element.classList.remove('entering')
  // Reading the layout makes the page take note that the class was gone.
  void element.offsetWidth
  element.classList.add('entering')
}
