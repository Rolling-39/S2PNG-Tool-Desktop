import { invoke, open, save, listen } from './polyfill.js';

// ── State ──
var logEntries       = [];
var currentPanel     = 'encode';
var encFilePath      = null;
var encFileSize      = 0;       // bytes
var decFilePath      = null;
var batchMode        = 'encode';
var encStartTime     = 0;
var decStartTime     = 0;
var batchStartTime   = 0;
var progressTimer    = null;    // interval for real-time elapsed display

// ── Progress bar real-time clock ──
function startProgressTimer(getStartFn, getTimeId) {
    stopProgressTimer();
    progressTimer = setInterval(function () {
        var elapsed = ((performance.now() - getStartFn()) / 1000).toFixed(1);
        var el = document.getElementById(getTimeId);
        if (el) el.textContent = elapsed + 's';
    }, 200);
}
function stopProgressTimer() {
    if (progressTimer) { clearInterval(progressTimer); progressTimer = null; }
}

// ── DOM Ready ──
document.addEventListener('DOMContentLoaded', function () {
    buildUI();
    wireWindowControls();
    wireSidebar();
    wireEncodePanel();
    wireDecodePanel();
    wireBatchPanel();
    showPanel('encode');
});

// ── Snackbar ──
function snack(msg) {
    var el = document.createElement('div');
    el.className = 'snackbar'; el.textContent = msg;
    document.body.appendChild(el);
    setTimeout(function () { el.remove(); }, 2500);
}

// ── Logging ──
function addLog(file, op, status, msg) {
    var now = new Date();
    var t = now.toLocaleTimeString('zh-CN', { hour:'2-digit', minute:'2-digit', second:'2-digit' });
    logEntries.unshift({ time:t, file:file, op:op, status:status, msg:msg||'' });
    if (logEntries.length > 200) logEntries.pop();
    renderLog();
}
function renderLog() {
    var c = document.getElementById('logList');
    if (!c) return;
    if (!logEntries.length) { c.innerHTML = '<div style="padding:20px;text-align:center;color:var(--on-surface-variant)">暂无操作记录</div>'; return; }
    c.innerHTML = logEntries.map(function(e){
        var cls = e.status==='ok'?'success':'fail';
        return '<div class="result-item '+cls+'"><span class="icon">'+(e.status==='ok'?'OK':'!!')+'</span>'
            +'<span style="color:var(--on-surface-variant);font-size:11px">'+e.time+'</span>'
            +'<span class="name">'+escHtml(e.file)+'</span>'
            +'<span class="msg">'+escHtml(e.op)+(e.msg?' - '+escHtml(e.msg):'')+'</span></div>';
    }).join('');
}

// ── Build UI ──
function buildUI() {
    var content = document.getElementById('content');
    content.innerHTML = ''

    // ── Encode ──
    + '<div class="panel" id="panel-encode">'
    + '<div class="card"><div class="card-header">文件编码 (File → PNG)</div>'
    + '<div class="input-row">'
    + '<input class="text-input" id="encInput" placeholder="选择要编码的文件..." readonly />'
    + '<button class="btn btn-outline" id="encPickFile">选择文件</button>'
    + '</div>'
    + '<div class="input-row">'
    + '<input class="text-input" id="encOutput" placeholder="输出路径 (默认: 原文件名.png)" />'
    + '</div>'
    + '<div id="encFileInfo" style="padding:6px 14px;border-radius:8px;background:var(--primary-container);font-size:12px;color:var(--primary);margin-bottom:4px;display:none"></div>'
    + '<label class="checkbox-row" style="margin-bottom:4px"><input type="checkbox" id="encSplit" /> 拆分为分片</label>'
    + '<div id="encSplitOpts" style="display:none;margin-bottom:8px">'
    + '<div id="encChunkInfo" style="padding:6px 14px;border-radius:8px;background:var(--primary-container);font-size:12px;color:var(--primary);margin-bottom:4px"></div>'
    + '<div class="input-row" style="align-items:center">'
    + '<span style="font-size:13px;white-space:nowrap">每个</span>'
    + '<input class="text-input" id="encChunkSize" placeholder="大小" value="100" style="width:80px;flex:none" />'
    + '<span style="font-size:13px">MB</span>'
    + '</div></div>'
    + '<div class="input-row">'
    + '<input class="text-input" id="encHexKey" placeholder="十六进制密钥 (可选)" style="font-family:var(--mono)" />'
    + '</div>'
    + '<div class="input-row">'
    + '<input class="text-input" id="encWidth" placeholder="图像宽度" value="600" style="width:120px;flex:none" />'
    + '<label class="checkbox-row"><input type="checkbox" id="encSquare" checked /> 正方形</label>'
    + '</div>'
    + '<div class="input-row">'
    + '<input class="text-input" id="encBanner" placeholder="横幅文字 (空 = 无横幅)" value="" />'
    + '</div></div>'
    + '<div class="progress-hidden" id="encProgress">'
    + '<div class="progress-bar"><div class="progress-fill" id="encProgressFill" style="width:0%"></div></div>'
    + '<div class="progress-text"><span id="encProgressPct">0%</span><span id="encProgressMsg"></span><span id="encProgressTime">0.0s</span></div>'
    + '</div>'
    + '<div class="btn-row">'
    + '<button class="btn btn-primary" id="encBtn">开始编码</button>'
    + '<button class="btn btn-danger" id="encCancel" disabled>取消</button>'
    + '</div>'
    + '<div class="result-scroll" id="encResult" style="display:none"></div>'
    + '</div>'

    // ── Decode ──
    + '<div class="panel" id="panel-decode">'
    + '<div class="card"><div class="card-header">文件解码 (PNG → File)</div>'
    + '<div class="input-row">'
    + '<input class="text-input" id="decInput" placeholder="选择要解码的 PNG 文件..." readonly />'
    + '<button class="btn btn-outline" id="decPickFile">选择 PNG</button>'
    + '</div>'
    + '<div class="input-row">'
    + '<input class="text-input" id="decOutput" placeholder="输出路径 (默认: 自动检测)" />'
    + '</div>'
    + '<div class="input-row">'
    + '<input class="text-input" id="decHexKey" placeholder="十六进制密钥 (可选)" style="font-family:var(--mono)" />'
    + '</div>'
    + '<div class="btn-row">'
    + '<button class="btn btn-primary" id="decBtn">开始解码</button>'
    + '<button class="btn btn-danger" id="decCancel" disabled>取消</button>'
    + '</div></div>'

    + '<div class="card" style="margin-top:8px">'
    + '<div class="card-header">分片解码 (多个 PNG → 合并)</div>'
    + '<div class="input-row">'
    + '<input class="text-input" id="decChunkInput" placeholder="选择任意一个分片 PNG..." readonly />'
    + '<button class="btn btn-outline" id="decChunkPick">选择分片</button>'
    + '</div>'
    + '<div class="input-row">'
    + '<input class="text-input" id="decChunkOutput" placeholder="合并输出路径..." />'
    + '</div>'
    + '<div id="decChunkInfo" style="display:none;padding:6px 14px;border-radius:8px;background:var(--primary-container);font-size:12px;color:var(--primary);margin-bottom:4px"></div>'
    + '<div class="btn-row">'
    + '<button class="btn btn-primary" id="decChunkBtn">合并解码</button>'
    + '<button class="btn btn-danger" id="decChunkCancel" disabled>取消</button>'
    + '</div></div>'

    + '<div class="progress-hidden" id="decProgress">'
    + '<div class="progress-bar"><div class="progress-fill" id="decProgressFill" style="width:0%"></div></div>'
    + '<div class="progress-text"><span id="decProgressPct">0%</span><span id="decProgressMsg"></span><span id="decProgressTime">0.0s</span></div>'
    + '</div>'
    + '<div class="result-scroll" id="decResult" style="display:none"></div>'
    + '</div>'

    // ── Batch ──
    + '<div class="panel" id="panel-batch">'
    + '<div class="card"><div class="card-header">批量处理</div>'
    + '<div style="display:flex;gap:10px;margin-bottom:12px">'
    + '<button class="btn btn-outline" id="batchEncMode" style="background:var(--primary);color:var(--on-primary)">编码 (→PNG)</button>'
    + '<button class="btn btn-outline" id="batchDecMode">解码 (→File)</button></div>'
    + '<div class="input-row">'
    + '<input class="text-input" id="batchSrcDir" placeholder="源目录路径..." />'
    + '<button class="btn btn-outline" id="batchPickSrc">选择目录</button></div>'
    + '<div class="input-row">'
    + '<input class="text-input" id="batchOutDir" placeholder="输出目录路径 (默认: 源目录)..." />'
    + '<button class="btn btn-outline" id="batchPickOut">选择目录</button></div>'
    + '<div class="input-row">'
    + '<input class="text-input" id="batchHexKey" placeholder="十六进制密钥 (可选)" style="font-family:var(--mono)" /></div>'
    // Encode-only options
    + '<div id="batchEncOpts">'
    + '<div class="input-row">'
    + '<input class="text-input" id="batchWidth" placeholder="图像宽度" value="600" style="width:120px;flex:none" />'
    + '<label class="checkbox-row"><input type="checkbox" id="batchSquare" checked /> 正方形</label>'
    + '</div>'
    + '<div class="input-row">'
    + '<input class="text-input" id="batchBanner" placeholder="横幅文字 (空 = 无横幅)" value="" />'
    + '</div></div>'
    + '</div>'
    + '<div class="progress-hidden" id="batchProgress">'
    + '<div style="margin-bottom:8px;font-size:12px;color:var(--on-surface-variant)">文件进度</div>'
    + '<div class="progress-bar"><div class="progress-fill" id="batchFileFill" style="width:0%"></div></div>'
    + '<div class="progress-text"><span id="batchFilePct">0/0</span><span id="batchFileTime">0.0s</span></div>'
    + '<div style="margin-top:12px;margin-bottom:8px;font-size:12px;color:var(--on-surface-variant)">当前文件字节进度</div>'
    + '<div class="progress-bar"><div class="progress-fill" id="batchByteFill" style="width:0%"></div></div>'
    + '<div class="progress-text"><span id="batchBytePct">0%</span></div></div>'
    + '<div class="btn-row">'
    + '<button class="btn btn-primary" id="batchBtn">开始批量处理</button>'
    + '<button class="btn btn-danger" id="batchCancel" disabled>取消</button></div>'
    + '<div class="result-list" id="batchResults"></div>'
    + '</div>'

    // ── Log ──
    + '<div class="panel" id="panel-log">'
    + '<div class="card"><div class="card-header">操作日志</div>'
    + '<div style="margin-bottom:10px"><button class="btn btn-text" id="logClear">清除日志</button></div>'
    + '<div class="result-list" id="logList"></div></div>'
    + '</div>';

    document.getElementById('logClear').addEventListener('click', function(){ logEntries=[]; renderLog(); snack('日志已清除'); });
}

function escHtml(s){ return String(s).replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;'); }
function fmtSize(bytes){
    if (bytes < 1024) return bytes + ' B';
    if (bytes < 1048576) return (bytes/1024).toFixed(1) + ' KB';
    if (bytes < 1073741824) return (bytes/1048576).toFixed(1) + ' MB';
    return (bytes/1073741824).toFixed(2) + ' GB';
}

// ── Window ──
function wireWindowControls() {
    document.getElementById('tbMin').addEventListener('click', function(){ invoke('minimize_window'); });
    document.getElementById('tbMax').addEventListener('click', function(){ invoke('toggle_maximize_window'); });
    document.getElementById('tbClose').addEventListener('click', function(){ invoke('close_app_window'); });
}

// ── Sidebar ──
function wireSidebar() {
    document.querySelectorAll('#sidebarNav .nav-item').forEach(function(b){
        b.addEventListener('click', function(){ showPanel(this.getAttribute('data-panel')); });
    });
}
function showPanel(name) {
    currentPanel = name;
    document.querySelectorAll('.panel').forEach(function(p){ p.classList.remove('active'); });
    var t = document.getElementById('panel-'+name); if (t) t.classList.add('active');
    document.querySelectorAll('#sidebarNav .nav-item').forEach(function(b){
        b.classList.toggle('active', b.getAttribute('data-panel')===name);
    });
}

// ── Encode Panel ──
var SINGLE_PNG_LIMIT = 4000000000; // ~3.7 GB

function wireEncodePanel() {
    var splitCb  = document.getElementById('encSplit');
    var splitOpts = document.getElementById('encSplitOpts');
    var chunkInfo = document.getElementById('encChunkInfo');
    var fileInfo  = document.getElementById('encFileInfo');
    var chunkSizeInput = document.getElementById('encChunkSize');
    var outputInput = document.getElementById('encOutput');

    function isTooBigForSinglePNG() {
        return encFileSize && encFileSize > SINGLE_PNG_LIMIT;
    }
    function warnTooBig() {
        fileInfo.style.display = 'block';
        fileInfo.textContent = '文件超出单个PNG大小限制（最大约 3.7 GB），请勾选"拆分为分片"';
        fileInfo.style.background = 'rgba(226,75,74,0.12)';
        fileInfo.style.color = '#E24B4A';
    }
    function clearWarn() {
        fileInfo.style.background = '';
        fileInfo.style.color = 'var(--primary)';
    }

    // Toggle split options
    splitCb.addEventListener('change', function () {
        splitOpts.style.display = this.checked ? 'block' : 'none';
        if (encFilePath) {
            if (this.checked) {
                outputInput.value = encFilePath.replace(/[\\/][^\\/]*$/, '');
                outputInput.placeholder = '输出目录';
                clearWarn();
            } else {
                outputInput.value = encFilePath + '.png';
                outputInput.placeholder = '输出路径 (默认: 原文件名.png)';
                if (isTooBigForSinglePNG()) warnTooBig();
            }
        }
        updateChunkInfo();
    });

    chunkSizeInput.addEventListener('input', updateChunkInfo);

    function updateChunkInfo() {
        if (!splitCb.checked || !encFileSize) { chunkInfo.style.display = 'none'; return; }
        var cs = parseInt(chunkSizeInput.value) || 100;
        if (cs < 1) cs = 1;
        var cnt = Math.ceil(encFileSize / (cs * 1024 * 1024));
        chunkInfo.style.display = 'block';
        chunkInfo.textContent = '将拆分为 ' + cnt + ' 个分片 (每个 ' + cs + ' MB)，输出到 ' + outputInput.value;
    }

    document.getElementById('encPickFile').addEventListener('click', async function () {
        var result = await open({ multiple: false });
        if (result) {
            encFilePath = typeof result === 'string' ? result : result[0];
            document.getElementById('encInput').value = encFilePath;
            outputInput.value = encFilePath + '.png';

            // Show file size info
            try {
                encFileSize = await invoke('file_size', { path: encFilePath });
                fileInfo.style.display = 'block';
                clearWarn();
                if (isTooBigForSinglePNG() && !splitCb.checked) {
                    warnTooBig();
                } else {
                    fileInfo.textContent = '文件大小: ' + fmtSize(encFileSize);
                }
                updateChunkInfo();
            } catch(e) {
                fileInfo.style.display = 'none';
            }
        }
    });

    document.getElementById('encBtn').addEventListener('click', async function () {
        if (!encFilePath) { snack('请先选择文件'); return; }
        var useSplit = splitCb.checked;
        if (!useSplit && isTooBigForSinglePNG()) { snack('文件超出单个PNG大小限制，请勾选"拆分为分片"'); return; }

        var hexKey = document.getElementById('encHexKey').value || null;
        var width  = parseInt(document.getElementById('encWidth').value) || 600;
        var square = document.getElementById('encSquare').checked;
        var banner = document.getElementById('encBanner').value;

        await invoke('reset_cancel_flag');
        encStartTime = performance.now();
        startProgressTimer(function(){ return encStartTime; }, 'encProgressTime');

        var pDiv = document.getElementById('encProgress');
        var btn  = document.getElementById('encBtn');
        var cBtn = document.getElementById('encCancel');
        var rDiv = document.getElementById('encResult');
        pDiv.classList.remove('progress-hidden');
        btn.disabled = true; cBtn.disabled = false;
        rDiv.style.display = 'none';
        setEncProgress(0, '', '0.0s');

        try {
            if (useSplit) {
                var outDir = outputInput.value;
                if (!outDir) { snack('请填写输出目录'); return; }
                var csMB = parseInt(chunkSizeInput.value) || 100;
                var paths = await invoke('encode_chunked', {
                    inputPath: encFilePath, outDir: outDir,
                    hexKey: hexKey, width: width, square: square, banner: banner,
                    chunkSizeMb: csMB
                });
                var elapsed = ((performance.now() - encStartTime) / 1000).toFixed(1);
                rDiv.style.display = 'block';
                rDiv.textContent = '分片编码完成 (' + paths.length + ' 个文件)\n' + paths.join('\n') + '\n耗时: ' + elapsed + 's';
                addLog(encFilePath, '分片编码', 'ok', paths.length + ' 片');
                snack('分片编码完成');
            } else {
                var output = outputInput.value || encFilePath + '.png';
                await invoke('encode_file_stream', {
                    inputPath: encFilePath, outputPath: output,
                    hexKey: hexKey, width: width, square: square, banner: banner
                });
                var elapsed = ((performance.now() - encStartTime) / 1000).toFixed(1);
                rDiv.style.display = 'block';
                rDiv.textContent = '编码完成: ' + output + '\n耗时: ' + elapsed + 's';
                addLog(encFilePath, '编码', 'ok', output);
                snack('编码完成');
            }
        } catch(e) {
            rDiv.style.display = 'block';
            rDiv.textContent = '编码失败: ' + (e.message || e);
            addLog(encFilePath, '编码', 'fail', String(e.message||e));
            snack('编码失败');
        } finally {
            stopProgressTimer();
            pDiv.classList.add('progress-hidden');
            btn.disabled = false; cBtn.disabled = true;
        }
    });

    document.getElementById('encCancel').addEventListener('click', async function () {
        await invoke('cancel_operation');
        snack('正在取消...');
    });
}

function setEncProgress(pct, msg, timeStr) {
    document.getElementById('encProgressFill').style.width = pct + '%';
    document.getElementById('encProgressPct').textContent = pct + '%';
    document.getElementById('encProgressMsg').textContent = msg || '';
    document.getElementById('encProgressTime').textContent = timeStr || '';
}

// ── Decode Panel (single file) ──
function wireDecodePanel() {
    // Single file
    document.getElementById('decPickFile').addEventListener('click', async function () {
        var result = await open({ multiple: false, filters: [{ name:'PNG', extensions:['png'] }] });
        if (result) {
            decFilePath = typeof result === 'string' ? result : result[0];
            document.getElementById('decInput').value = decFilePath;
            document.getElementById('decOutput').value = decFilePath.replace(/\.png$/i, '');
        }
    });

    document.getElementById('decBtn').addEventListener('click', async function () {
        if (!decFilePath) { snack('请先选择 PNG 文件'); return; }
        var output = document.getElementById('decOutput').value || decFilePath.replace(/\.png$/i, '');
        var hexKey = document.getElementById('decHexKey').value || null;
        await invoke('reset_cancel_flag');
        decStartTime = performance.now();
        startProgressTimer(function(){ return decStartTime; }, 'decProgressTime');

        var pDiv = document.getElementById('decProgress');
        var btn  = document.getElementById('decBtn');
        var cBtn = document.getElementById('decCancel');
        var rDiv = document.getElementById('decResult');
        pDiv.classList.remove('progress-hidden');
        btn.disabled = true; cBtn.disabled = false;
        rDiv.style.display = 'none';
        setDecProgress(0, '', '0.0s');

        try {
            await invoke('decode_file_stream', { inputPath: decFilePath, outputPath: output, hexKey: hexKey });
            var elapsed = ((performance.now() - decStartTime) / 1000).toFixed(1);
            rDiv.style.display = 'block';
            rDiv.textContent = '解码完成: ' + output + '\n耗时: ' + elapsed + 's';
            addLog(decFilePath, '解码', 'ok', output);
            snack('解码完成');
        } catch(e) {
            rDiv.style.display = 'block';
            rDiv.textContent = '解码失败: ' + (e.message || e);
            addLog(decFilePath, '解码', 'fail', String(e.message||e));
            snack('解码失败');
        } finally {
            stopProgressTimer();
            pDiv.classList.add('progress-hidden');
            btn.disabled = false; cBtn.disabled = true;
        }
    });
    document.getElementById('decCancel').addEventListener('click', async function () {
        await invoke('cancel_operation'); snack('正在取消...');
    });

    // ── Chunked decode ──
    var chunkPath = null;
    document.getElementById('decChunkPick').addEventListener('click', async function () {
        var result = await open({ multiple: false, filters: [{ name:'PNG', extensions:['png'] }] });
        if (result) {
            chunkPath = typeof result === 'string' ? result : result[0];
            document.getElementById('decChunkInput').value = chunkPath;
            document.getElementById('decChunkOutput').value = chunkPath.replace(/\.s2png\.\d+\.png$/i, '');

            // Discover siblings
            try {
                var info = await invoke('discover_chunk_info', { firstPng: chunkPath });
                var el = document.getElementById('decChunkInfo');
                el.style.display = 'block';
                el.textContent = '发现 ' + info.count + ' 个分片，将合并解码';
            } catch(e) {
                document.getElementById('decChunkInfo').style.display = 'none';
            }
        }
    });

    document.getElementById('decChunkBtn').addEventListener('click', async function () {
        if (!chunkPath) { snack('请先选择分片 PNG'); return; }
        var output = document.getElementById('decChunkOutput').value;
        if (!output) { snack('请填写合并输出路径'); return; }
        var hexKey = document.getElementById('decHexKey').value || null;

        await invoke('reset_cancel_flag');
        decStartTime = performance.now();
        startProgressTimer(function(){ return decStartTime; }, 'decProgressTime');

        var pDiv = document.getElementById('decProgress');
        var btn  = document.getElementById('decChunkBtn');
        var cBtn = document.getElementById('decChunkCancel');
        var rDiv = document.getElementById('decResult');
        pDiv.classList.remove('progress-hidden');
        btn.disabled = true; cBtn.disabled = false;
        rDiv.style.display = 'none';
        setDecProgress(0, '', '0.0s');

        try {
            await invoke('decode_chunks', { firstPng: chunkPath, outputPath: output, hexKey: hexKey });
            var elapsed = ((performance.now() - decStartTime) / 1000).toFixed(1);
            rDiv.style.display = 'block';
            rDiv.textContent = '合并解码完成: ' + output + '\n耗时: ' + elapsed + 's';
            addLog(chunkPath, '合并解码', 'ok', output);
            snack('合并解码完成');
        } catch(e) {
            rDiv.style.display = 'block';
            rDiv.textContent = '合并解码失败: ' + (e.message || e);
            addLog(chunkPath, '合并解码', 'fail', String(e.message||e));
            snack('合并解码失败');
        } finally {
            stopProgressTimer();
            pDiv.classList.add('progress-hidden');
            btn.disabled = false; cBtn.disabled = true;
        }
    });
    document.getElementById('decChunkCancel').addEventListener('click', async function () {
        await invoke('cancel_operation'); snack('正在取消...');
    });
}

function setDecProgress(pct, msg, timeStr) {
    document.getElementById('decProgressFill').style.width = pct + '%';
    document.getElementById('decProgressPct').textContent = pct + '%';
    document.getElementById('decProgressMsg').textContent = msg || '';
    document.getElementById('decProgressTime').textContent = timeStr || '';
}

// ── Batch ──
function wireBatchPanel() {
    document.getElementById('batchEncMode').addEventListener('click', function(){
        batchMode='encode';
        this.style.background='var(--primary)'; this.style.color='var(--on-primary)';
        document.getElementById('batchDecMode').style.background=''; document.getElementById('batchDecMode').style.color='';
        document.getElementById('batchEncOpts').style.display = '';
    });
    document.getElementById('batchDecMode').addEventListener('click', function(){
        batchMode='decode';
        this.style.background='var(--primary)'; this.style.color='var(--on-primary)';
        document.getElementById('batchEncMode').style.background=''; document.getElementById('batchEncMode').style.color='';
        document.getElementById('batchEncOpts').style.display = 'none';
    });
    document.getElementById('batchPickSrc').addEventListener('click', async function(){
        var r = await open({ directory:true, multiple:false });
        if (r) {
            document.getElementById('batchSrcDir').value = r;
            // Auto-fill output dir = source dir
            if (!document.getElementById('batchOutDir').value) {
                document.getElementById('batchOutDir').value = r;
            }
        }
    });
    document.getElementById('batchPickOut').addEventListener('click', async function(){
        var r = await open({ directory:true, multiple:false });
        if (r) document.getElementById('batchOutDir').value = r;
    });

    document.getElementById('batchBtn').addEventListener('click', async function () {
        var srcDir = document.getElementById('batchSrcDir').value;
        var outDir = document.getElementById('batchOutDir').value;
        if (!srcDir || !outDir) { snack('请填写源目录和输出目录'); return; }
        var hexKey = document.getElementById('batchHexKey').value || null;
        var width  = parseInt(document.getElementById('batchWidth').value) || 600;
        var square = document.getElementById('batchSquare').checked;
        var banner = document.getElementById('batchBanner').value;
        await invoke('reset_cancel_flag');
        batchStartTime = performance.now();
        startProgressTimer(function(){ return batchStartTime; }, 'batchFileTime');

        var pDiv = document.getElementById('batchProgress');
        var btn  = document.getElementById('batchBtn');
        var cBtn = document.getElementById('batchCancel');
        var rDiv = document.getElementById('batchResults');
        rDiv.innerHTML = '';
        pDiv.classList.remove('progress-hidden');
        btn.disabled = true; cBtn.disabled = false;
        setBatchFileProgress(0,0,'0.0s'); setBatchByteProgress(0);

        try {
            var cmd = batchMode==='encode' ? 'batch_encode' : 'batch_decode';
            var result = await invoke(cmd, { srcDir:srcDir, outDir:outDir, hexKey:hexKey, width:width, square:square, banner:banner });
            var elapsed = ((performance.now()-batchStartTime)/1000).toFixed(1);
            result.split('\n').forEach(function(line){
                if (!line) return;
                if (line.startsWith('[OK]')) rDiv.innerHTML += '<div class="result-item success"><span class="icon">OK</span><span class="name">'+escHtml(line.substring(4))+'</span></div>';
                else if (line.startsWith('[FAIL]')) {
                    var parts = line.substring(6).split(' - ');
                    rDiv.innerHTML += '<div class="result-item fail"><span class="icon">!!</span><span class="name">'+escHtml(parts[0])+'</span><span class="msg">'+escHtml(parts[1]||'')+'</span></div>';
                }
            });
            addLog(srcDir, '批量'+(batchMode==='encode'?'编码':'解码'), 'ok', '耗时 '+elapsed+'s');
            snack('批量处理完成');
        } catch(e) {
            addLog(srcDir, '批量', 'fail', String(e.message||e));
            snack('批量处理失败');
        } finally {
            stopProgressTimer();
            pDiv.classList.add('progress-hidden');
            btn.disabled = false; cBtn.disabled = true;
        }
    });
    document.getElementById('batchCancel').addEventListener('click', async function(){ await invoke('cancel_operation'); snack('正在取消...'); });
}

function setBatchFileProgress(done, total, timeStr){
    var pct = total>0 ? Math.round(done/total*100) : 0;
    document.getElementById('batchFileFill').style.width=pct+'%';
    document.getElementById('batchFilePct').textContent=done+' / '+total;
    document.getElementById('batchFileTime').textContent=timeStr||'';
}
function setBatchByteProgress(pct){
    document.getElementById('batchByteFill').style.width=pct+'%';
    document.getElementById('batchBytePct').textContent=pct+'%';
}

// ── Progress Events ──
listen('encode-progress', function(event){
    var p = event.payload;
    var elapsed = ((performance.now()-encStartTime)/1000).toFixed(1);
    setEncProgress(p.percent, p.chunk||p.msg||'', elapsed+'s');
});
listen('decode-progress', function(event){
    var p = event.payload;
    var elapsed = ((performance.now()-decStartTime)/1000).toFixed(1);
    setDecProgress(p.percent, p.msg||'', elapsed+'s');
});
listen('batch-file-progress', function(event){
    var p = event.payload;
    var elapsed = ((performance.now()-batchStartTime)/1000).toFixed(1);
    setBatchFileProgress(p.done, p.total, elapsed+'s');
});
listen('batch-byte-progress', function(event){
    setBatchByteProgress(event.payload.percent);
});
