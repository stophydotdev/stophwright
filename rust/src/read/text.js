const text = () => {
  const body = document.body;
  if (!body || document.readyState === 'loading') return 0;
  const code = 'script, style, noscript, template';
  const clipped = (node, style) => {
    if (style.position !== 'absolute' && style.position !== 'fixed') return false;
    if (style.overflow === 'visible' && style.clip === 'auto') return false;
    const box = node.getBoundingClientRect();
    return box.width <= 1 || box.height <= 1;
  };
  const seen = (node) => node.checkVisibility({ visibilityProperty: true })
    || (getComputedStyle(node).display === 'contents' && getComputedStyle(node).visibility === 'visible');
  const accept = (node) => {
    if (node.nodeType === 3) {
      return node.data.trim() && seen(node.parentElement) ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_SKIP;
    }
    if (node.matches(code)) return NodeFilter.FILTER_REJECT;
    const style = getComputedStyle(node);
    return style.display === 'none' || clipped(node, style) ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_SKIP;
  };
  const walk = document.createTreeWalker(body, NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT, accept);
  let length = 0;
  while (length < MOST && walk.nextNode()) length += walk.currentNode.data.trim().replace(/\s+/g, ' ').length;
  return length;
};
