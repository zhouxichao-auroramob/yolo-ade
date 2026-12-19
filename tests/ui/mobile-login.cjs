// 运行前用 NODE_PATH 指向 playwright-core，CHROMIUM_PATH 指向本地 Chromium。
const { chromium } = require('playwright-core');
const { readFileSync } = require('node:fs');
const { resolve } = require('node:path');
const assert = require('node:assert/strict');

(async () => {
  const browser = await chromium.launch({ executablePath: process.env.CHROMIUM_PATH, headless: true });
  try {
    const page = await browser.newPage({ viewport: { width: 720, height: 620 }, deviceScaleFactor: 2 });
    await page.setContent('<html lang="zh-CN" data-theme="dark"><body><div id="pop" class="pop pop-mobile"></div></body></html>');
    const ui = resolve(__dirname, '../../app/ui');
    await page.addStyleTag({ path: resolve(ui, 'app.css') });
    const source = readFileSync(resolve(ui, 'app.js'), 'utf8');
    const panel = source.slice(source.indexOf('let mobileBusy ='), source.indexOf('function popHtml('));
    await page.addScriptTag({ content: `
      const $ = selector => document.querySelector(selector);
      const S = {mobile:{enabled:false},pop:{kind:'mobile'}};
      const esc = v => String(v || '');
      const renderSettings = () => {};
      const placePop = () => {};
      const toast = text => window.notice = text;
      function renderPop() { $('#pop').innerHTML = mobilePanel(); updateMailButton(); }
      async function invoke(_, req) {
        if (req.action === 'mail') {
          window.requests = (window.requests || 0) + 1;
          if (window.failMail) throw window.failMail;
          return {};
        }
        if (req.action === 'code' && req.code === '123456') return {enabled:true,email:req.email};
        throw '验证码不正确或已失效';
      }
      ${panel}
      document.addEventListener('click', e => { if (e.target.dataset.mobile) mobileAccess(e.target.dataset.mobile); });
      renderPop();
    ` });
    const mail = page.locator('[data-mobile=mail]');
    const email = page.locator('#mobile-email');
    assert.equal(await mail.isDisabled(), true);
    assert.match(await page.locator('#pop').textContent(), /自动创建 ADE 账号/);
    if (process.env.ADE_LOGIN_SCREENSHOT) await page.locator('#pop').screenshot({ path: process.env.ADE_LOGIN_SCREENSHOT });
    const note = page.locator('#mobile-feedback');
    await email.fill('12345678');
    await mail.click();
    assert.match(await note.textContent(), /@qq.com/);
    assert.equal(await page.evaluate(() => window.requests || 0), 0);
    if (process.env.ADE_ERROR_SCREENSHOT) await page.locator('#pop').screenshot({ path: process.env.ADE_ERROR_SCREENSHOT });
    await email.fill('tester@example.org');
    await page.evaluate(() => window.failMail = '邮件服务暂不可用');
    await mail.click();
    assert.equal(await note.textContent(), '邮件服务暂不可用');
    assert.equal(await mail.isEnabled(), true);
    await page.evaluate(() => window.failMail = '验证码已发送，请在 30 秒后重新获取。');
    await mail.click();
    assert.equal(await mail.isDisabled(), true);
    await email.fill('second@example.org');
    await page.evaluate(() => window.failMail = false);
    await mail.click();
    assert.match(await note.textContent(), /5 分钟/);
    assert.match(await mail.textContent(), /秒后重发/);
    assert.equal(await mail.isDisabled(), true);
    await email.fill('other@example.org');
    assert.equal(await mail.isEnabled(), true);
    await email.fill('second@example.org');
    await page.locator('[data-mobile=loginForm]').click();
    assert.equal(await page.locator('#mobile-password').isVisible(), true);
    await page.locator('[data-mobile=codeForm]').click();
    assert.equal(await email.inputValue(), 'second@example.org');
    assert.equal(await mail.isDisabled(), true);
    await page.locator('#mobile-code').fill('123456');
    await page.locator('[data-mobile=code]').click();
    assert.equal(await page.locator('[data-mobile=qr]').isVisible(), true);
    console.log('通过：验证码默认入口、发信失败、重发倒计时、切换邮箱和登录方式、登录后生成二维码入口');
  } finally {
    await browser.close();
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
